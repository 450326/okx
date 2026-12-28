package com.okx.trading.nativeapp;

import android.Manifest;
import android.app.NativeActivity;
import android.app.Dialog;
import android.os.Build;
import android.os.Bundle;
import android.view.KeyEvent;
import android.view.Window;
import android.view.WindowManager;
import java.util.concurrent.atomic.AtomicBoolean;
import android.content.Intent;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.pm.PackageInfo;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.provider.Settings;
import java.io.File;
import java.io.FileNotFoundException;
import java.util.Arrays;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.SurfaceTexture;
import android.hardware.Camera;
import android.view.Gravity;
import android.view.TextureView;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.TextView;
import java.nio.ByteBuffer;
import java.util.concurrent.atomic.AtomicReference;

// NativeActivity remains the app entry point. No camera service or external scanner.
@SuppressWarnings("deprecation")
public final class OKXActivity extends NativeActivity {
    private final AtomicReference<String> walletResponse = new AtomicReference<>();
    @Override protected void onNewIntent(Intent incoming) {
        super.onNewIntent(incoming);
        Uri uri = incoming.getData();
        if (Intent.ACTION_VIEW.equals(incoming.getAction()) && uri != null &&
                "okxaiagent".equals(uri.getScheme()) && "wallet".equals(uri.getHost()) &&
                uri.toString().length() < 12288) walletResponse.set(uri.toString());
    }
    public String takeWalletResponse() { return walletResponse.getAndSet(null); }
    private static final int PERMISSION = 421;
    private final AtomicReference<byte[]> frame = new AtomicReference<>();
    private Camera camera;
    private FrameLayout overlay;
    private Dialog scannerWindow;
    private final AtomicBoolean back = new AtomicBoolean();
    private final AtomicBoolean suspended = new AtomicBoolean();
    public void protectWallet() {
        runOnUiThread(() -> getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE));
    }
    public void unprotectWallet() {
        runOnUiThread(() -> getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE));
    }
    public boolean takeSuspend() { return suspended.getAndSet(false); }
    private boolean requested;
    private boolean asking;
    private int dp(int n) { return Math.round(n * getResources().getDisplayMetrics().density); }

    // NativeActivity uses a separate input queue. Slint's default unhandled
    // Back finishes the activity on recent Android. Keep navigation in the UI.
    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (Build.VERSION.SDK_INT >= 33) BackApi33.register(this);
    }
    private static final class BackApi33 {
        static void register(OKXActivity activity) {
            activity.getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                android.window.OnBackInvokedDispatcher.PRIORITY_OVERLAY, activity::onBackPressed);
        }
    }
    @Override public void onBackPressed() {
        if (requested) stop(1);
        else back.set(true);
    }
    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getKeyCode() != KeyEvent.KEYCODE_BACK) return super.dispatchKeyEvent(event);
        if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) onBackPressed();
        return true;
    }
    public boolean takeBack() { return back.getAndSet(false); }

    // Called by the native event loop.
    public void openScanner() {
        frame.set(null);
        runOnUiThread(() -> {
            if (requested) return;
            requested = true;
            if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                presentScanner();
            } else {
                asking = true;
                try { requestPermissions(new String[]{Manifest.permission.CAMERA}, PERMISSION); }
                catch (RuntimeException denied) { asking = false; stop(2); }
            }
        });
    }
    public byte[] readScanner() { return frame.getAndSet(null); }
    public void closeScanner() { runOnUiThread(() -> stop(0)); }

    // Read grants cover one APK only. Database snapshots and credentials are never served.
    public static final class UpdateFile extends ContentProvider {
        static final String AUTH = "com.okx.trading.nativeapp.updates";
        static final String TYPE = "application/vnd.android.package-archive";
        @Override public boolean onCreate() { return true; }
        private File resolve(Uri uri) {
            String name = uri.getLastPathSegment();
            if (!AUTH.equals(uri.getAuthority()) || uri.getPathSegments().size() != 1 ||
                name == null || !name.matches("OKX-(?:AI-Agent|Native)-[A-Za-z0-9.-]+-(arm64-v8a|armeabi-v7a)\\.apk"))
                throw new SecurityException();
            return new File(new File(getContext().getFilesDir(), "updates"), name);
        }
        @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
            if (!"r".equals(mode)) throw new SecurityException();
            return ParcelFileDescriptor.open(resolve(uri), ParcelFileDescriptor.MODE_READ_ONLY);
        }
        @Override public Cursor query(Uri uri, String[] columns, String where, String[] args, String order) {
            File file = resolve(uri);
            if (columns == null) columns = new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
            MatrixCursor cursor = new MatrixCursor(columns);
            MatrixCursor.RowBuilder row = cursor.newRow();
            for (String c : columns) {
                if (OpenableColumns.DISPLAY_NAME.equals(c)) row.add(file.getName());
                else if (OpenableColumns.SIZE.equals(c)) row.add(file.length());
                else row.add(null);
            }
            return cursor;
        }
        @Override public String getType(Uri uri) { return TYPE; }
        @Override public Uri insert(Uri u, ContentValues v) { throw new UnsupportedOperationException(); }
        @Override public int update(Uri u, ContentValues v, String w, String[] a) { throw new UnsupportedOperationException(); }
        @Override public int delete(Uri u, String w, String[] a) { throw new UnsupportedOperationException(); }
    }
    public int installUpdate(String path) {
        try {
            File apk = new File(path);
            if (!new File(getFilesDir(), "updates").getCanonicalFile().equals(apk.getCanonicalFile().getParentFile())) return -1;
            PackageManager pm = getPackageManager();
            PackageInfo next = pm.getPackageArchiveInfo(path, PackageManager.GET_SIGNATURES);
            PackageInfo current = pm.getPackageInfo(getPackageName(), PackageManager.GET_SIGNATURES);
            if (next == null || !getPackageName().equals(next.packageName) || next.versionCode <= current.versionCode) return -1;
            if (next.signatures == null || next.signatures.length == 0 ||
                    !Arrays.equals(current.signatures, next.signatures)) return 2;
            if (!pm.canRequestPackageInstalls()) {
                startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName())));
                return 1;
            }
            Uri uri = new Uri.Builder().scheme("content").authority(UpdateFile.AUTH).appendPath(apk.getName()).build();
            startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(uri, UpdateFile.TYPE)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION));
            return 0;
        } catch (Exception unavailable) { return -1; }
    }
    // News headlines link to third-party https pages. Open them in the system browser.
    public void openExternalNews(String url) {
        runOnUiThread(() -> {
            try {
                Uri uri = Uri.parse(url);
                if (!"https".equalsIgnoreCase(uri.getScheme()) || uri.getHost() == null) return;
                startActivity(new Intent(Intent.ACTION_VIEW, uri));
            } catch (Exception ignored) {}
        });
    }

    @Override public void onRequestPermissionsResult(int id, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(id, permissions, results);
        if (id != PERMISSION) return;
        asking = false;
        if (!requested) return;
        if (results.length == 0 || results[0] != PackageManager.PERMISSION_GRANTED) stop(2);
        else getWindow().getDecorView().post(() -> { if (requested) presentScanner(); });
    }

    private void presentScanner() {
        if (isFinishing() || isDestroyed()) { stop(1); return; }
        if (overlay != null) return;
        try { showCameraWindow(); } catch (RuntimeException unavailable) { stop(3); }
    }

    // NativeActivity takes the main window surface. A separate, accelerated
    // dialog owns its TextureView and the camera's Back/cancel actions.
    private void showCameraWindow() {
        overlay = new FrameLayout(this);
        overlay.setBackgroundColor(Color.BLACK);
        TextureView preview = new TextureView(this);
        preview.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
            public void onSurfaceTextureAvailable(SurfaceTexture surface, int w, int h) {
                if (requested && overlay != null && preview.getParent() == overlay && camera == null) openCamera(preview, surface);
            }
            public void onSurfaceTextureSizeChanged(SurfaceTexture surface, int w, int h) {}
            public void onSurfaceTextureUpdated(SurfaceTexture surface) {}
            public boolean onSurfaceTextureDestroyed(SurfaceTexture surface) {
                if (camera != null && preview.getParent() == overlay) stop(1);
                return true;
            }
        });
        overlay.addView(preview, new FrameLayout.LayoutParams(-1, -1, Gravity.CENTER));
        TextView title = new TextView(this);
        title.setText("将另一台设备的二维码放入画面");
        title.setTextColor(Color.WHITE);
        title.setBackgroundColor(0xB0000000);
        title.setGravity(Gravity.CENTER);
        title.setTextSize(17);
        FrameLayout.LayoutParams heading = new FrameLayout.LayoutParams(-1, dp(58), Gravity.TOP);
        heading.topMargin = dp(42);
        overlay.addView(title, heading);
        Button cancel = new Button(this);
        cancel.setText("取消扫码");
        cancel.setOnClickListener(v -> stop(1));
        FrameLayout.LayoutParams footer = new FrameLayout.LayoutParams(dp(165), dp(54), Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        footer.bottomMargin = dp(48);
        overlay.addView(cancel, footer);
        scannerWindow = new Dialog(this, android.R.style.Theme_Material_NoActionBar_Fullscreen);
        Window window = scannerWindow.getWindow();
        window.addFlags(WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED |
                        WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        scannerWindow.setContentView(overlay);
        scannerWindow.setOnCancelListener(d -> { if (d == scannerWindow) stop(1); });
        scannerWindow.show();
        window.setLayout(-1, -1);
    }

    private void openCamera(TextureView view, SurfaceTexture surface) {
        try {
            Camera.CameraInfo info = new Camera.CameraInfo();
            int id = 0;
            for (; id < Camera.getNumberOfCameras(); id++) {
                Camera.getCameraInfo(id, info);
                if (info.facing == Camera.CameraInfo.CAMERA_FACING_BACK) break;
            }
            if (id == Camera.getNumberOfCameras()) {
                if (id == 0) { stop(3); return; }
                id = 0;
                Camera.getCameraInfo(id, info);
            }
            camera = Camera.open(id);
            Camera.Parameters p = camera.getParameters();
            Camera.Size best = null;
            for (Camera.Size size : p.getSupportedPreviewSizes()) {
                if (size.width > 1920 || size.height > 1920) continue;
                if (best == null || Math.abs(size.width - 800) < Math.abs(best.width - 800)) best = size;
            }
            if (best == null) { stop(3); return; }
            final int w = best.width, h = best.height;
            p.setPreviewSize(w, h);
            p.setPreviewFormat(ImageFormat.NV21);
            if (p.getSupportedFocusModes() != null &&
                p.getSupportedFocusModes().contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE))
                p.setFocusMode(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE);
            camera.setParameters(p);
            int degrees = getWindowManager().getDefaultDisplay().getRotation() * 90;
            int orientation = (info.orientation - degrees + 360) % 360;
            camera.setDisplayOrientation(orientation);
            int pw = orientation % 180 == 0 ? w : h;
            int ph = orientation % 180 == 0 ? h : w;
            float scale = Math.min((float)overlay.getWidth()/pw, (float)overlay.getHeight()/ph);
            view.setLayoutParams(new FrameLayout.LayoutParams(Math.round(pw*scale), Math.round(ph*scale), Gravity.CENTER));
            camera.setPreviewTexture(surface);
            camera.setPreviewCallback((pixels, source) -> {
                if (camera != source || pixels == null || pixels.length < w*h || frame.get() != null) return;
                // Only copy a single grayscale plane on demand. Never persist the image.
                frame.set(ByteBuffer.allocate(4+w*h).putShort((short)w).putShort((short)h).put(pixels,0,w*h).array());
            });
            camera.startPreview();
        } catch (Exception e) { stop(3); }
    }

    private void stop(int status) {
        requested = false;
        if (camera != null) {
            Camera c = camera;
            camera = null;
            try { c.setPreviewCallback(null); c.stopPreview(); } catch (RuntimeException ignored) {}
            try { c.release(); } catch (RuntimeException ignored) {}
        }
        overlay = null;
        if (scannerWindow != null) {
            Dialog old = scannerWindow;
            scannerWindow = null;
            if (old.isShowing()) old.dismiss();
        }
        frame.set(status == 0 ? null : new byte[]{(byte)status});
    }
    @Override protected void onPause() {
        if (requested && !asking) stop(1);
        // The Rust event loop may sleep until resume. Consume this before
        // processing any queued wallet replies or confirmation actions.
        back.set(false);
        suspended.set(true);
        super.onPause();
    }
    @Override protected void onDestroy() {
        stop(1);
        super.onDestroy();
    }
}
