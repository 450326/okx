#include <errno.h>
#include <glib-unix.h>
#include <gtk/gtk.h>
#include <stdbool.h>
#include <sys/prctl.h>
#include <unistd.h>
#include <webkit2/webkit2.h>

#define ORIGIN "okx://localhost/"
#define START ORIGIN "index.html"

extern const char *okx_command(void *service, const char *command);

int okx_watch_parent(unsigned parent) {
    if (prctl(PR_SET_PDEATHSIG, SIGKILL) == -1) return -1;
    if ((unsigned)getppid() == parent) return 0;
    errno = ESRCH;
    return -1;
}

typedef struct {
    WebKitWebView *view;
    GtkWidget *toggle;
    void *service;
    const char *dir, *probe, *state;
    bool ready, conflict, testing, passed;
    gint64 start;
} Desktop;

static void asset(WebKitURISchemeRequest *request, gpointer data) {
    Desktop *app = data;
    const char *uri = webkit_uri_scheme_request_get_uri(request);
    const char *mime = NULL;
    if (g_str_equal(uri, START)) mime = "text/html";
    else if (g_str_has_prefix(uri, ORIGIN "assets/") &&
             g_regex_match_simple("^[A-Za-z0-9_.-]+\\.(js|css)$", uri + strlen(ORIGIN "assets/"), 0, 0))
        mime = g_str_has_suffix(uri, ".js") ? "text/javascript" : "text/css";

    g_autoptr(GError) error = NULL;
    if (mime) {
        g_autofree char *file = g_build_filename(app->dir, "frontend", uri + strlen(ORIGIN), NULL);
        g_autoptr(GMappedFile) map = g_mapped_file_new(file, FALSE, &error);
        if (map) {
            g_autoptr(GBytes) bytes = g_mapped_file_get_bytes(map);
            g_autoptr(GInputStream) stream = g_memory_input_stream_new_from_bytes(bytes);
            webkit_uri_scheme_request_finish(request, stream, g_bytes_get_size(bytes), mime);
            return;
        }
    } else {
        g_set_error_literal(&error, G_IO_ERROR, G_IO_ERROR_NOT_FOUND, "Unknown app resource");
    }
    g_warning("Cannot load app resource: %s", error->message);
    webkit_uri_scheme_request_finish_error(request, error);
}

static gboolean policy(WebKitWebView *view, WebKitPolicyDecision *decision,
                       WebKitPolicyDecisionType type, gpointer data) {
    if (type == WEBKIT_POLICY_DECISION_TYPE_RESPONSE) return FALSE;
    if (type == WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION) {
        WebKitNavigationAction *action = webkit_navigation_policy_decision_get_navigation_action(
            WEBKIT_NAVIGATION_POLICY_DECISION(decision));
        const char *uri = webkit_uri_request_get_uri(webkit_navigation_action_get_request(action));
        if (g_str_equal(uri, START) || g_str_has_prefix(uri, START "#")) return FALSE;
    }
    webkit_policy_decision_ignore(decision);
    return TRUE;
}

static void evaluate(Desktop *app, const char *script) {
    webkit_web_view_evaluate_javascript(app->view, script, -1, NULL, NULL, NULL, NULL, NULL);
}

static void update(Desktop *app, const char *command) {
    const char *state = okx_command(app->service, command);
    if (!state) return;
    if (g_strcmp0(app->state, state) != 0) {
        bool running = g_str_equal(state, "running");
        GtkWidget *image = gtk_image_new_from_icon_name(
            running ? "media-playback-pause-symbolic" : "media-playback-start-symbolic",
            GTK_ICON_SIZE_BUTTON);
        gtk_button_set_image(GTK_BUTTON(app->toggle), image);
        gtk_widget_set_sensitive(app->toggle, !g_str_equal(state, "starting"));
    }
    app->state = state;
    if (app->testing) g_print("%s -> %s\n", command, state);
    g_autofree char *script = g_strdup_printf(
        "window.dispatchEvent(new MessageEvent('okx-backend',{data:{state:'%s',port:3000}}))", state);
    evaluate(app, script);
}

static void message(WebKitUserContentManager *manager, WebKitJavascriptResult *result, gpointer data) {
    Desktop *app = data;
    const char *uri = webkit_web_view_get_uri(app->view);
    if (!uri || !(g_str_equal(uri, START) || g_str_has_prefix(uri, START "#"))) return;
    JSCValue *value = webkit_javascript_result_get_js_value(result);
    if (!jsc_value_is_string(value)) return;
    g_autofree char *cmd = jsc_value_to_string(value);
    if (g_str_equal(cmd, "ui-ready")) {
        app->ready = true;
        update(app, "status");
    } else if (app->testing && (g_str_equal(cmd, "verified") || g_str_equal(cmd, "failed"))) {
        app->passed = g_str_equal(cmd, "verified");
        gtk_main_quit();
    } else if (!g_str_equal(cmd, "tick")) {
        update(app, cmd);
    }
}

static gboolean tick(gpointer data) {
    Desktop *app = data;
    update(app, "tick");
    if (app->testing && app->ready && app->probe && app->state &&
        g_str_equal(app->state, app->conflict ? "error" : "running")) {
        g_print("Window and service gate ready after %ld ms\n",
                (long)((g_get_monotonic_time() - app->start) / 1000));
        evaluate(app, app->conflict ?
            "window.webkit.messageHandlers.okx.postMessage(document.querySelector('.backend-gate .error')?'verified':'failed')" :
            app->probe);
        app->probe = NULL;
    }
    if (app->testing && g_get_monotonic_time() - app->start > 55 * G_TIME_SPAN_SECOND) {
        g_warning("Timed out, UI ready=%d, service=%s", app->ready, app->state ? app->state : "unknown");
        gtk_main_quit();
    }
    return G_SOURCE_CONTINUE;
}

static gboolean stop(gpointer data) {
    gtk_main_quit();
    return G_SOURCE_REMOVE;
}

static void service_button(GtkButton *button, gpointer data) {
    Desktop *app = data;
    update(app, g_strcmp0(app->state, "running") == 0 ? "pause" : "start");
}

int okx_window(void *service, const char *dir, const char *home, const char *probe, bool conflict) {
    Desktop app = { .dir = dir, .service = service, .probe = probe, .testing = probe != NULL,
                    .conflict = conflict, .start = g_get_monotonic_time() };
    g_set_prgname("okx-trading");
    g_set_application_name("OKX Trading");
    if (!gtk_init_check(NULL, NULL)) {
        g_printerr("A Wayland or X11 desktop session is required.\n");
        return 1;
    }
    g_autofree char *storage = g_build_filename(home, "webview", NULL);
    g_autofree char *cache = g_build_filename(home, "cache", NULL);
    g_autoptr(WebKitWebsiteDataManager) data = webkit_website_data_manager_new(
        "base-data-directory", storage, "base-cache-directory", cache, NULL);
    g_autoptr(WebKitWebContext) ctx = webkit_web_context_new_with_website_data_manager(data);
    webkit_web_context_register_uri_scheme(ctx, "okx", asset, &app, NULL);
    WebKitSecurityManager *security = webkit_web_context_get_security_manager(ctx);
    webkit_security_manager_register_uri_scheme_as_cors_enabled(security, "okx");
    webkit_security_manager_register_uri_scheme_as_secure(security, "okx");
    app.view = WEBKIT_WEB_VIEW(webkit_web_view_new_with_context(ctx));
    WebKitUserContentManager *manager = webkit_web_view_get_user_content_manager(app.view);
    g_signal_connect(manager, "script-message-received::okx", G_CALLBACK(message), &app);
    if (!webkit_user_content_manager_register_script_message_handler(manager, "okx")) return 1;
    g_signal_connect(app.view, "decide-policy", G_CALLBACK(policy), NULL);

    GtkWidget *window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_default_size(GTK_WINDOW(window), 1180, 760);
    gtk_window_set_title(GTK_WINDOW(window), "OKX Trading");
    g_autofree char *icon = g_build_filename(dir, "okx-trading.svg", NULL);
    gtk_window_set_icon_from_file(GTK_WINDOW(window), icon, NULL);
    GtkWidget *bar = gtk_header_bar_new();
    gtk_header_bar_set_title(GTK_HEADER_BAR(bar), "OKX Trading");
    gtk_header_bar_set_show_close_button(GTK_HEADER_BAR(bar), TRUE);
    GtkWidget *toggle = gtk_button_new_from_icon_name("media-playback-pause-symbolic", GTK_ICON_SIZE_BUTTON);
    app.toggle = toggle;
    gtk_widget_set_sensitive(toggle, FALSE);
    gtk_widget_set_tooltip_text(toggle, "暂停或启动本地服务 / Pause or start local service");
    g_signal_connect(toggle, "clicked", G_CALLBACK(service_button), &app);
    gtk_header_bar_pack_start(GTK_HEADER_BAR(bar), toggle);
    gtk_window_set_titlebar(GTK_WINDOW(window), bar);
    gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(app.view));
    g_signal_connect(window, "destroy", G_CALLBACK(gtk_main_quit), NULL);
    g_unix_signal_add(SIGINT, stop, NULL);
    g_unix_signal_add(SIGTERM, stop, NULL);
    g_timeout_add(100, tick, &app);
    gtk_widget_show_all(window);
    webkit_web_view_load_uri(app.view, START);
    gtk_main();
    return app.testing && !app.passed;
}
