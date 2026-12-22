package org.messengpui.nativeapp;

/** A suggested name and type for Android's Save a copy picker.
 * Never use chat text, an account ID or a sender's path as a media filename. */
final class AttachmentExport {
    final String name, mime;

    private AttachmentExport(String name, String mime) {
        this.name = name;
        this.mime = mime;
    }

    static AttachmentExport of(String name, String mime) { return new AttachmentExport(name, mime); }

    private static boolean matches(byte[] bytes, int start, String prefix) {
        if (bytes == null || bytes.length - start < prefix.length()) return false;
        for (int i=0; i<prefix.length(); ++i) if ((bytes[start+i] & 255) != prefix.charAt(i)) return false;
        return true;
    }

    static String cleanName(String value) {
        if (value == null) return "Attachment";
        // Android document providers can impose a byte limit even on a short character string.
        StringBuilder name = new StringBuilder();
        int bytes = 0;
        for (int i=0; i<Math.min(1024, value.length()) && name.length()<160;) {
            int cp = value.codePointAt(i);
            i += Character.charCount(cp);
            if (Character.isISOControl(cp) || Character.getType(cp) == Character.FORMAT
                    || Character.getType(cp) == Character.SURROGATE
                    || cp=='/' || cp=='\\' || cp=='"' || cp==':' || cp==0x2028 || cp==0x2029) continue;
            if (name.length()==0 && (cp=='.' || Character.isWhitespace(cp) || Character.isSpaceChar(cp))) continue;
            bytes += cp < 128 ? 1 : cp < 2048 ? 2 : cp < 65536 ? 3 : 4;
            if (bytes > 200) break;
            name.appendCodePoint(cp);
        }
        String clean = name.toString().trim();
        return clean.isEmpty() ? "Attachment" : clean;
    }

    /** A gallery refuses many files of one name, so the time joins it: {@code Photo 20261222-153012-045.jpg}. */
    String galleryName(long now, java.util.TimeZone zone) {
        java.text.SimpleDateFormat stamp = new java.text.SimpleDateFormat("yyyyMMdd-HHmmss-SSS", java.util.Locale.US);
        stamp.setTimeZone(zone);
        int dot = name.lastIndexOf('.');
        String base = dot < 0 ? name : name.substring(0, dot), extension = dot < 0 ? "" : name.substring(dot);
        return cleanName(base + " " + stamp.format(new java.util.Date(now)) + extension);
    }

    static String filename(NativeWebSession.Part part, String body) {
        // Encrypted documents store their name in the message body. A plain
        // caption can contain unrelated private text, even for a single file.
        return cleanName(part.token == 0 && part.kind == NativeInbox.KIND_DOCUMENT ? body : part.filename);
    }

    static String label(NativeWebSession.Part part) {
        String name = filename(part, null);
        String type = NativeInbox.Message.placeholder(part.kind);
        return "Attachment".equals(name) ? type : type + " · " + name;
    }

    static AttachmentExport suggest(int kind, String title, byte[] data, boolean loop) {
        if (GifTranscoder.isGif(data)) return new AttachmentExport("Animation.gif", "image/gif");
        boolean mp4 = matches(data, 4, "ftyp") && data.length >= 12
                && (matches(data, 8, "iso") || matches(data, 8, "mp4") || matches(data, 8, "M4A ")
                    || matches(data, 8, "M4V ") || matches(data, 8, "avc1"));
        if (kind == NativeInbox.KIND_IMAGE || kind == NativeInbox.KIND_STICKER) {
            String base = kind == NativeInbox.KIND_STICKER ? "Sticker" : "Photo";
            if (matches(data, 0, "\u00ff\u00d8\u00ff")) return new AttachmentExport(base + ".jpg", "image/jpeg");
            if (matches(data, 0, "\u0089PNG\r\n\032\n")) return new AttachmentExport(base + ".png", "image/png");
            if (StickerTray.isWebp(data)) return new AttachmentExport(base + ".webp", "image/webp");
        } else if (kind == NativeInbox.KIND_VIDEO && mp4) {
            return new AttachmentExport(loop ? "Animation.mp4" : "Video.mp4", "video/mp4");
        } else if (kind == NativeInbox.KIND_VOICE || kind == NativeInbox.KIND_AUDIO) {
            String base = kind == NativeInbox.KIND_VOICE ? "Voice note" : "Audio";
            if (mp4) return new AttachmentExport(base + ".m4a", "audio/mp4");
            if (matches(data, 0, "OggS")) return new AttachmentExport(base + ".ogg", "audio/ogg");
            if (matches(data, 0, "ID3")) return new AttachmentExport(base + ".mp3", "audio/mpeg");
            if (matches(data, 0, "RIFF") && matches(data, 8, "WAVE"))
                return new AttachmentExport(base + ".wav", "audio/wav");
        } else if (kind == NativeInbox.KIND_DOCUMENT) {
            String name = cleanName(title);
            if (matches(data, 0, "%PDF-"))
                return new AttachmentExport(name.toLowerCase(java.util.Locale.ROOT).endsWith(".pdf") ? name : name + ".pdf", "application/pdf");
            return new AttachmentExport(name, "application/octet-stream");
        }
        return new AttachmentExport("Attachment", "application/octet-stream");
    }

    static int[] videoSize(int width, int height, String rotation) {
        if (width < 1 || height < 1 || width > 32768 || height > 32768)
            throw new IllegalArgumentException("Invalid video dimensions");
        return "90".equals(rotation) || "270".equals(rotation)
                ? new int[]{height, width} : new int[]{width, height};
    }
}
