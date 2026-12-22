package org.messengpui.nativeapp;

public final class ShareInputTest {
    private static int assertions;

    private static void check(boolean value, String what) {
        assertions++;
        if (!value) throw new AssertionError(what);
    }

    public static void main(String[] args) {
        check("hello".equals(ShareInput.text("  hello\n")), "trimmed");
        check(ShareInput.text(null) == null && ShareInput.text(" \n") == null, "nothing to say");
        StringBuilder longText = new StringBuilder();
        for (int i = 0; i < ShareInput.MAX_TEXT; i++) longText.append('a');
        check(ShareInput.text(longText) != null && ShareInput.text(longText + "a") == null, "the composer's limit");
        StringBuilder wide = new StringBuilder();
        for (int i = 0; i < ShareInput.MAX_TEXT / 2; i++) wide.append('\u20ac');
        check(ShareInput.text(wide) == null, "counted in bytes");
        check("".equals(ShareInput.caption(null)) && "".equals(ShareInput.caption("   "))
                && "snow 🎿\n雪".equals(ShareInput.caption(" snow 🎿\n雪 ")), "optional caption preserves Unicode");
        check(ShareInput.caption(wide) == null && ShareInput.caption("\ud800") == null,
                "never trim a long caption to fit or replace a broken surrogate");

        String self = "org.example.self";
        check(ShareInput.readable("content", "photos", "org.example.photos", self), "another app's file");
        check(ShareInput.readable("content", "photos", "", self), "a provider this app cannot see");
        check(!ShareInput.readable("content", "capture", self, self), "never this app's own storage");
        check(!ShareInput.readable("content", ShareInput.authority("0@" + self + ".capture"), "", self)
                && !ShareInput.readable("content", "", "", self), "reject own and missing authorities even without a lookup");
        check(!ShareInput.readable("file", "", "", self) && !ShareInput.readable(null, "photos", "", self)
                && !ShareInput.readable("content", null, "", self), "only a provider's address");
        check("capture".equals(ShareInput.authority("0@capture")) && "capture".equals(ShareInput.authority("a@b@capture"))
                && "capture".equals(ShareInput.authority("capture")) && ShareInput.authority(null) == null,
                "a user part hides nothing");

        check("image/png".equals(ShareInput.mime("image/png", "text/plain")), "the provider knows best");
        check("video/mp4".equals(ShareInput.mime(null, "Video/MP4")), "else what the app claims");
        check("application/octet-stream".equals(ShareInput.mime(null, "image/*"))
                && "application/octet-stream".equals(ShareInput.mime("bad", null))
                && "application/octet-stream".equals(ShareInput.mime(null, "a/b\"; x")), "never a pattern or a header");
        check(ShareInput.kind("image/png") == NativeInbox.KIND_IMAGE && ShareInput.kind("video/mp4") == NativeInbox.KIND_VIDEO
                && ShareInput.kind("audio/mp4") == NativeInbox.KIND_AUDIO
                && ShareInput.kind("text/plain") == NativeInbox.KIND_DOCUMENT, "kinds");
        System.out.println("ShareInputTest: " + assertions + " assertions passed");
    }
}
