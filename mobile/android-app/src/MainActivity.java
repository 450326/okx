package com.okx.trading;

import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.view.Gravity;
import android.view.WindowInsets;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.widget.Toast;
import android.window.OnBackInvokedDispatcher;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.util.Collections;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public final class MainActivity extends Activity {
    private static final String HOST = "appassets.androidplatform.net";
    private static final String START = "https://" + HOST + "/index.html";
    private static final String NETWORK = "android.permission.ACCESS_LOCAL_NETWORK";
    private static final Pattern ASSET = Pattern.compile("/assets/[A-Za-z0-9._-]+\\.(js|css)");
    private WebView browser;
    private FrameLayout root;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        root = new FrameLayout(this);
        root.setBackgroundColor(Color.rgb(15, 17, 22));
        setContentView(root);
        if (Build.VERSION.SDK_INT >= 30) applyInsets();
        if (Build.VERSION.SDK_INT >= 33) registerBack();
        try {
            browser = new WebView(this);
            configureBrowser();
        } catch (RuntimeException | LinkageError error) {
            // Some manufacturers ship a disabled or separately installed WebView.
            showProviderMessage();
        }
    }

    private void applyInsets() {
        getWindow().setDecorFitsSystemWindows(false);
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            Insets safe = insets.getInsets(WindowInsets.Type.systemBars()
                    | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            view.setPadding(safe.left, safe.top, safe.right, safe.bottom);
            return WindowInsets.CONSUMED;
        });
        root.requestApplyInsets();
    }

    private void registerBack() {
        getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::goBack);
    }

    @Override public void onBackPressed() { goBack(); }

    private void goBack() {
        if (browser != null && browser.canGoBack()) browser.goBack();
        else moveTaskToBack(true);
    }

    private void configureBrowser() {
        WebSettings settings = browser.getSettings();
        Matcher version = Pattern.compile("Chrome/(\\d+)").matcher(settings.getUserAgentString());
        if (version.find() && Integer.parseInt(version.group(1)) < 80) {
            showProviderMessage();
            return;
        }
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setSupportMultipleWindows(false);
        browser.setBackgroundColor(Color.rgb(15, 17, 22));
        browser.setWebChromeClient(new WebChromeClient());
        browser.setWebViewClient(new LocalClient());
        root.addView(browser);
        browser.loadUrl(START);
    }

    private void showProviderMessage() {
        releaseBrowser();
        TextView message = new TextView(this);
        message.setText(R.string.update_webview);
        message.setPadding(52, 52, 52, 52);
        message.setGravity(Gravity.CENTER);
        message.setTextSize(17);
        root.addView(message);
    }

    private static boolean isApp(Uri uri) {
        return "https".equals(uri.getScheme()) && HOST.equals(uri.getEncodedAuthority());
    }

    private final class LocalClient extends WebViewClient {
        @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            Uri uri = request.getUrl();
            if (!isApp(uri)) return true;
            if ("/request-local-network".equals(uri.getPath())) {
                if (Build.VERSION.SDK_INT >= 37 && request.isForMainFrame() && request.hasGesture()) {
                    if (checkSelfPermission(NETWORK) == PackageManager.PERMISSION_GRANTED) {
                        Toast.makeText(MainActivity.this, R.string.granted, Toast.LENGTH_SHORT).show();
                    } else {
                        requestPermissions(new String[]{NETWORK}, 1);
                    }
                }
                return true;
            }
            return false;
        }

        @Override public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            Uri uri = request.getUrl();
            if (!isApp(uri)) return null;
            String path = uri.getEncodedPath();
            // Never resolve arbitrary paths on disk or send requests for missing files to the network.
            String file = null;
            String mime = "text/html";
            if (path != null && ASSET.matcher(path).matches()) {
                file = path.substring(1);
                mime = path.endsWith(".js") ? "text/javascript" : "text/css";
            } else if (request.isForMainFrame()) {
                file = "index.html";
            }
            if (file != null) {
                try {
                    return new WebResourceResponse(mime, "UTF-8", 200, "OK",
                            Collections.singletonMap("Cache-Control", "no-store"), getAssets().open(file));
                } catch (IOException ignored) { /* Return a local 404 below. */ }
            }
            return new WebResourceResponse("text/plain", "UTF-8", 404, "Not Found",
                    Collections.emptyMap(), new ByteArrayInputStream(new byte[0]));
        }

        @Override public void onPageFinished(WebView view, String url) {
            if (Build.VERSION.SDK_INT >= 37 && isApp(Uri.parse(url))) {
                view.evaluateJavascript("document.documentElement.dataset.lanPermission='true'", null);
            }
        }

        @Override public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            releaseBrowser();
            if (!detail.didCrash() && !isFinishing()) recreate();
            else showProviderMessage();
            return true;
        }
    }

    @Override public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(code, permissions, results);
        if (code == 1) {
            boolean ok = results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED;
            Toast.makeText(this, ok ? R.string.granted : R.string.denied, Toast.LENGTH_SHORT).show();
        }
    }

    private void releaseBrowser() {
        if (browser == null) return;
        root.removeView(browser);
        browser.destroy();
        browser = null;
    }

    @Override protected void onDestroy() {
        releaseBrowser();
        super.onDestroy();
    }
}
