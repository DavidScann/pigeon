package org.messengpui.nativeapp;

import java.nio.charset.StandardCharsets;

/** Byte signatures are hints for the document picker. No extension triggers an open or execution. */
public final class AttachmentExportTest {
    private static int checks;
    private static void check(boolean value) {
        if (!value) throw new AssertionError("attachment export check " + (checks + 1));
        ++checks;
    }
    private static void expect(int kind, String header, boolean loop, String name, String mime) {
        AttachmentExport value = AttachmentExport.suggest(kind, "../report", header.getBytes(StandardCharsets.ISO_8859_1), loop);
        check(value.name.equals(name));
        check(value.mime.equals(mime));
    }

    public static void main(String[] args) {
        expect(NativeInbox.KIND_IMAGE, "\u00ff\u00d8\u00ff",false, "Photo.jpg","image/jpeg");
        expect(NativeInbox.KIND_IMAGE, "\u0089PNG\r\n\032\n",false, "Photo.png","image/png");
        expect(NativeInbox.KIND_IMAGE, "GIF89a123456",false, "Animation.gif","image/gif");
        expect(NativeInbox.KIND_STICKER, "RIFF1234WEBP1234",false, "Sticker.webp","image/webp");
        expect(NativeInbox.KIND_VIDEO, "1234ftypmp42",false, "Video.mp4","video/mp4");
        expect(NativeInbox.KIND_VIDEO, "1234ftypisom",true, "Animation.mp4","video/mp4");
        expect(NativeInbox.KIND_AUDIO, "1234ftypM4A ",false, "Audio.m4a","audio/mp4");
        expect(NativeInbox.KIND_AUDIO, "ID3",false, "Audio.mp3","audio/mpeg");
        expect(NativeInbox.KIND_AUDIO, "RIFF1234WAVE",false, "Audio.wav","audio/wav");
        expect(NativeInbox.KIND_VOICE, "OggS",false,"Voice note.ogg","audio/ogg");
        expect(NativeInbox.KIND_DOCUMENT, "%PDF-1.4",false, "report.pdf","application/pdf");
        expect(NativeInbox.KIND_DOCUMENT, "",false, "report","application/octet-stream");
        expect(NativeInbox.KIND_VIDEO, "1234ftypavif",false,"Attachment","application/octet-stream");
        expect(NativeInbox.KIND_VIDEO, "1234ftyp",true,"Attachment","application/octet-stream");
        expect(NativeInbox.KIND_IMAGE, "GIF",false,"Attachment","application/octet-stream");
        check("Attachment".equals(AttachmentExport.cleanName(null)));
        check("Attachment".equals(AttachmentExport.cleanName(" ../...\n\u202e")));
        check("photo.jpg".equals(AttachmentExport.cleanName("  ../pho\\to\u202e.\u0000jpg")));
        check("😀".equals(AttachmentExport.cleanName("\ud800😀\udc00")));
        NativeWebSession.Part document = new NativeWebSession.Part(44, NativeInbox.KIND_DOCUMENT, "../budget.pdf");
        check(AttachmentExport.filename(document,"not a filename").equals("budget.pdf"));
        check(AttachmentExport.label(document).equals("📄 File · budget.pdf"));
        check(AttachmentExport.filename(new NativeWebSession.Part(45, NativeInbox.KIND_DOCUMENT, null),"caption").equals("Attachment"));
        check(AttachmentExport.filename(new NativeWebSession.Part(0, NativeInbox.KIND_DOCUMENT, null),"stored.pdf").equals("stored.pdf"));
        check(AttachmentExport.label(new NativeWebSession.Part(46, NativeInbox.KIND_VIDEO, null)).equals("🎥 Video"));
        StringBuilder many = new StringBuilder();
        for (int i=0; i<260; ++i) many.append("🚲");
        String shortName = AttachmentExport.cleanName(many.toString());
        check(shortName.getBytes(StandardCharsets.UTF_8).length==200 && shortName.endsWith("🚲"));
        for (String rotation : new String[]{"90","270","0","180",null}) {
            int[] size = AttachmentExport.videoSize(640,320,rotation);
            boolean turn = "90".equals(rotation) || "270".equals(rotation);
            check(size[0]==(turn ? 320 : 640) && size[1]==(turn ? 640 : 320));
        }
        for (int bad : new int[]{-1,0,32769,Integer.MAX_VALUE}) {
            try { AttachmentExport.videoSize(1,bad,null); throw new AssertionError("unbounded dimensions"); }
            catch (IllegalArgumentException expected) { checks++; }
        }
        check(LegacyGif.frameTime(-1,1000)==0 && LegacyGif.frameTime(14,0)==0);
        check(LegacyGif.frameTime(1999,1000)==999 && LegacyGif.frameTime(2000,1000)==0);
        check(LegacyGif.frameTime(5_000_000_007L,1000)==7);
        System.out.println("AttachmentExportTest passed " + checks + " checks");
    }
}
