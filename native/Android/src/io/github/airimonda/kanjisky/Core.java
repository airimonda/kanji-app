package io.github.airimonda.kanjisky;

import java.io.IOException;

/** The Rust core: database, grading, pages and import. See src/android.rs. */
final class Core {
    static final class Reply {
        final int status;
        final String mime;
        final byte[] body;

        Reply(int status, String mime, byte[] body) {
            this.status = status;
            this.mime = mime;
            this.body = body;
        }
    }

    static {
        System.loadLibrary("kanji_app");
    }

    static native long open(String path) throws IOException;

    static native Reply request(long core, String method, String path, byte[] body);

    private Core() {}
}
