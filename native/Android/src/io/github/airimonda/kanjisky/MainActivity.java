package io.github.airimonda.kanjisky;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.speech.tts.TextToSpeech;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.JavascriptInterface;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;

/** Shows the core's pages in a web view. Nothing listens on a port. */
public final class MainActivity extends Activity {
    /** Never looked up: every request to it is answered by the core. */
    private static final String HOST = "localhost";
    private static final String HOME = "https://" + HOST + "/";

    /** Opened once per process; 0 before that. */
    private static long core;

    private FrameLayout root;
    private WebView web;
    private TextToSpeech voice;
    private volatile boolean voiceReady;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        root = new FrameLayout(this);
        root.setBackgroundColor(getColor(R.color.night));
        setContentView(root);
        if (Build.VERSION.SDK_INT >= 30) {
            // Keep clear of the system bars, the camera and the keyboard.
            getWindow().setDecorFitsSystemWindows(false);
            root.setOnApplyWindowInsetsListener((view, insets) -> {
                android.graphics.Insets in = insets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                view.setPadding(in.left, in.top, in.right, in.bottom);
                return WindowInsets.CONSUMED;
            });
        }
        voice = new TextToSpeech(this, status -> {
            if (status != TextToSpeech.SUCCESS || voice == null) return;
            voiceReady = voice.setLanguage(Locale.JAPAN) >= TextToSpeech.LANG_AVAILABLE;
            voice.setSpeechRate(0.9f);
        });
        say("Getting your sky ready…");
        Context app = getApplicationContext();
        new Thread(() -> {
            try {
                long opened = open(app);
                runOnUiThread(() -> show(opened));
            } catch (IOException e) {
                runOnUiThread(() -> say("Can't open your data: " + e.getMessage()));
            }
        }).start();
    }

    private static synchronized long open(Context app) throws IOException {
        if (core == 0) {
            File database = new File(app.getFilesDir(), "kanji.db");
            if (!database.exists()) {
                // The dictionaries. Written under another name first, so a
                // cut-off copy is never opened.
                File part = new File(app.getFilesDir(), "kanji.part");
                try (InputStream in = app.getAssets().open("seed.db");
                        OutputStream out = new FileOutputStream(part)) {
                    byte[] buffer = new byte[1 << 16];
                    for (int n; (n = in.read(buffer)) > 0; ) out.write(buffer, 0, n);
                }
                if (!part.renameTo(database)) throw new IOException("no room for the dictionaries");
            }
            core = Core.open(database.getPath());
        }
        return core;
    }

    private void say(String text) {
        TextView label = new TextView(this);
        label.setText(text);
        label.setTextColor(Color.WHITE);
        label.setTextSize(18);
        label.setGravity(Gravity.CENTER);
        label.setPadding(48, 48, 48, 48);
        root.removeAllViews();
        root.addView(label);
    }

    private void show(long core) {
        if (isDestroyed()) return;
        web = new WebView(this);
        web.setBackgroundColor(getColor(R.color.night));
        web.setOverScrollMode(View.OVER_SCROLL_NEVER);
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMediaPlaybackRequiresUserGesture(false);
        Bridge bridge = new Bridge();
        web.addJavascriptInterface(bridge, "KanjiAndroid");
        web.setWebViewClient(new Pages(core, bridge));
        root.removeAllViews();
        root.addView(web);
        web.loadUrl(HOME);
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        if (web != null && web.canGoBack()) web.goBack();
        else moveTaskToBack(true);
    }

    @Override
    protected void onDestroy() {
        if (web != null) {
            root.removeAllViews();
            web.destroy();
        }
        voice.shutdown();
        super.onDestroy();
    }

    /** What the page can call, as window.KanjiAndroid. */
    private final class Bridge {
        private final Map<String, byte[]> bodies = new ConcurrentHashMap<>();
        private final AtomicLong last = new AtomicLong();

        /** Keeps a request body; the request names it in X-Kanji-Body. */
        @JavascriptInterface
        public String hold(String body) {
            String id = Long.toString(last.incrementAndGet());
            bodies.put(id, body.getBytes(StandardCharsets.UTF_8));
            return id;
        }

        @JavascriptInterface
        public void speak(String text) {
            if (voiceReady) voice.speak(text, TextToSpeech.QUEUE_FLUSH, null, "word");
        }

        byte[] take(WebResourceRequest request) {
            for (Map.Entry<String, String> h : request.getRequestHeaders().entrySet()) {
                if (h.getKey().equalsIgnoreCase("X-Kanji-Body")) {
                    byte[] body = bodies.remove(h.getValue());
                    if (body != null) return body;
                }
            }
            return new byte[0];
        }
    }

    private final class Pages extends WebViewClient {
        private final long core;
        private final Bridge bridge;

        Pages(long core, Bridge bridge) {
            this.core = core;
            this.bridge = bridge;
        }

        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            Uri url = request.getUrl();
            if (!HOST.equals(url.getHost())) return answer(403, "text/plain", new byte[0]);
            String path = url.getEncodedPath();
            if (path == null || path.isEmpty()) path = "/";
            if (url.getEncodedQuery() != null) path += "?" + url.getEncodedQuery();
            Core.Reply reply = Core.request(core, request.getMethod(), path, bridge.take(request));
            return answer(reply.status, reply.mime, reply.body);
        }

        private WebResourceResponse answer(int status, String mime, byte[] body) {
            String type = mime.split(";")[0].trim();
            Map<String, String> headers = Map.of(
                    "Cache-Control", "no-store",
                    "Content-Security-Policy", "default-src 'self'; frame-ancestors 'none'");
            return new WebResourceResponse(type, "utf-8", status, status < 400 ? "OK" : "Error",
                    headers, new ByteArrayInputStream(body));
        }

        /** Links to other sites open in the browser. */
        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            Uri url = request.getUrl();
            if (HOST.equals(url.getHost())) return false;
            if ("https".equals(url.getScheme())) {
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, url));
                } catch (ActivityNotFoundException e) {
                    // No browser; nothing to do.
                }
            }
            return true;
        }

        /** Android stopped the page to free memory: start it again. */
        @Override
        public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            root.removeAllViews();
            view.destroy();
            web = null;
            show(core);
            return true;
        }
    }
}
