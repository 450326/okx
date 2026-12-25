package com.okx.trading.nativeapp;

import android.Manifest;
import android.app.NativeActivity;
import android.content.Intent;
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
    private static final int PERMISSION = 421;
    private final AtomicReference<byte[]> frame = new AtomicReference<>();
    private Camera camera;
    private FrameLayout overlay;
    private boolean requested;
    private boolean asking;
    private int dp(int n) { return Math.round(n * getResources().getDisplayMetrics().density); }

    // Called by the native event loop.
    public void openScanner() {
        frame.set(null);
        runOnUiThread(() -> {
            requested = true;
            if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                presentScanner();
            } else {
                asking = true;
                requestPermissions(new String[]{Manifest.permission.CAMERA}, PERMISSION);
            }
        });
    }
    public byte[] readScanner() { return frame.getAndSet(null); }
    public void closeScanner() { runOnUiThread(() -> stop(0)); }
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
        else presentScanner();
    }

    private void presentScanner() {
        if (isFinishing() || isDestroyed()) { stop(1); return; }
        if (overlay != null) return;
        overlay = new FrameLayout(this);
        overlay.setBackgroundColor(Color.BLACK);
        TextureView preview = new TextureView(this);
        preview.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
            public void onSurfaceTextureAvailable(SurfaceTexture surface, int w, int h) {
                if (requested && overlay != null) openCamera(preview, surface);
            }
            public void onSurfaceTextureSizeChanged(SurfaceTexture surface, int w, int h) {}
            public void onSurfaceTextureUpdated(SurfaceTexture surface) {}
            public boolean onSurfaceTextureDestroyed(SurfaceTexture surface) {
                if (camera != null) stop(1);
                return true;
            }
        });
        overlay.addView(preview, new FrameLayout.LayoutParams(-1, -1, Gravity.CENTER));
        TextView title = new TextView(this);
        title.setText("将电脑上的配对二维码放入画面");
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
        addContentView(overlay, new ViewGroup.LayoutParams(-1, -1));
    }

    private void openCamera(TextureView view, SurfaceTexture surface) {
        try {
            Camera.CameraInfo info = new Camera.CameraInfo();
            int id = 0;
            for (; id < Camera.getNumberOfCameras(); id++) {
                Camera.getCameraInfo(id, info);
                if (info.facing == Camera.CameraInfo.CAMERA_FACING_BACK) break;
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
            if (p.getSupportedFocusModes().contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE))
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
            c.release();
        }
        if (overlay != null) {
            FrameLayout old = overlay;
            overlay = null;
            if (old.getParent() instanceof ViewGroup) ((ViewGroup)old.getParent()).removeView(old);
        }
        frame.set(status == 0 ? null : new byte[]{(byte)status});
    }
    @Override protected void onPause() {
        if (requested && !asking) stop(1);
        super.onPause();
    }
    @Override protected void onDestroy() {
        stop(1);
        super.onDestroy();
    }
}
