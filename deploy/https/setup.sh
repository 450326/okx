#!/usr/bin/env bash
# Ubuntu / Debian，使用软件包自带的 caddy.service 和 /etc/caddy/Caddyfile。
set -euo pipefail
export LC_ALL=C

die() { echo "$*" >&2; exit 1; }

[[ $# == 1 || ( $# == 2 && $2 == --print ) ]] || die "用法：bash $0 api.your-domain.com [--print]"
domain=${1,,}
label='[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?'
[[ ${#domain} -le 253 && $domain =~ ^($label\.)+[a-z]([a-z0-9-]{0,61}[a-z0-9])?$ ]] ||
    die '请填写完整的公网域名，不带协议、端口、通配符或路径。'
case "$domain" in
    *.localhost|*.local|*.internal|*.home.arpa|*.invalid|*.test|*.example|\
    example.com|*.example.com|example.net|*.example.net|example.org|*.example.org)
        die '请把示例或内网域名替换成自己的公网域名。' ;;
esac

template="$(dirname "$0")/Caddyfile"
begin='# BEGIN okx-trading HTTPS'
end='# END okx-trading HTTPS'
render() {
    echo "$begin"
    # 固化域名，重启后不依赖当前终端的环境变量。
    sed 's/{$OKX_DOMAIN}/'"$domain"'/' "$template"
    echo "$end"
}
if [[ ${2:-} == --print ]]; then
    render
    exit
fi

config=/etc/caddy/Caddyfile
(( EUID == 0 )) || die '请使用 sudo bash 执行安装。'
[[ -f $config && ! -L $config ]] && command -v caddy >/dev/null ||
    die '请先安装 Caddy 软件包。自定义配置或符号链接请用 --print 手动合并。'
curl --noproxy '*' -fsS --max-time 5 http://127.0.0.1:3000/api/v1/health |
    grep -q '"okx-futures-backend"' || die '请先启动本机 127.0.0.1:3000 的交易后端。'
if command -v ss >/dev/null; then
    listeners=$(ss -H -ltn 'sport = :3000' | awk '{print $4}')
    if grep -Evq '^(127\.0\.0\.1|\[::1\]):3000$' <<<"$listeners"; then
        die '端口 3000 未限定在本机，可能绕过 HTTPS。请设置 HOST=127.0.0.1 并重启后端。'
    fi
fi

# 只管理一个站点。保留原文件的权限、其它域名和全局选项。
exec 9>/run/okx-https.lock
flock -n 9 || die '另一个 HTTPS 配置任务正在运行。'
candidate=$(mktemp "$config.tmp.XXXXXX")
trap 'rm -f -- "$candidate"' EXIT
cp -p "$config" "$candidate"
if grep -Fqx -e "$begin" -e "$end" "$config"; then
    awk -v b="$begin" -v e="$end" '
        $0 == b { if (seen++) exit 1; inside=1; next }
        $0 == e { if (!inside) exit 1; inside=0; next }
        !inside { print }
        END { if (inside) exit 1 }
    ' "$config" >"$candidate" || die '现有 OKX 配置标记不完整，请先检查 Caddyfile。'
else
    printf '\n' >>"$candidate"
fi
render >>"$candidate"
runuser -u caddy -- caddy validate --config "$candidate" --adapter caddyfile
systemctl enable caddy
if cmp -s "$config" "$candidate"; then
    systemctl start caddy
else
    backup=$(mktemp "$config.before-okx.XXXXXX")
    cp -p "$config" "$backup"
    echo "原配置备份：$backup"
    mv -f "$candidate" "$config"
    if ! systemctl reload-or-restart caddy; then
        cp -p "$backup" "$config"
        systemctl reload-or-restart caddy || echo '恢复服务失败，请查看 journalctl -u caddy。' >&2
        die 'Caddy 加载失败，已恢复原配置。'
    fi
fi
echo "配置已加载，签发证书需要一些时间。稍后执行 node $(dirname "$0")/check.mjs $domain"
