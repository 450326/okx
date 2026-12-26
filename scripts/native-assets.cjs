// The first renamed release also serves the filenames embedded in Alpha 7/8.
// That legacy endpoint will stay on the bridge release. Later releases use agent.json.
const suffixes = ['arm64-v8a.apk','armeabi-v7a.apk','iOS-unsigned.ipa','linux-x64.tar.xz','windows-x64-setup.exe','windows-x64.zip'];
const bridge = '2.1.0';
function assets(version) {
  const primary = suffixes.map(suffix => ({name:'OKX-AI-Agent-'+version+'-'+suffix}));
  if (version !== bridge) return primary;
  return primary.concat(primary.filter(f=>!f.name.endsWith('.zip')).map(f=>({
    name:f.name.replace('OKX-AI-Agent-','OKX-Native-'),source:f.name
  })));
}
function channels(version) {
  return version===bridge ? ['agent','native'] : ['agent'];
}
module.exports = {assets,channels,bridge};
