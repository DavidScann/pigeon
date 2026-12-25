package org.messengpui.nativeapp;

/**
 * Host checks for the pure camera-capture rules: the mime and file name per capture kind, and the
 * provider's fixed-path mapping that decides which cache file a capture URI may reach. No Android
 * runtime is touched, so these run on a plain JVM.
 */
public final class CameraCaptureTest {
    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    public static void main(String[] args) {
        // A photo is a JPEG, a video is an MP4 — the two formats every camera writes and the upload accepts.
        check(CameraCapture.mimeFor(false).equals("image/jpeg"), "a photo is a JPEG, got " + CameraCapture.mimeFor(false));
        check(CameraCapture.mimeFor(true).equals("video/mp4"), "a video is an MP4, got " + CameraCapture.mimeFor(true));
        check(CameraCapture.fileName(false).equals("capture.jpg"), "the photo file is capture.jpg");
        check(CameraCapture.fileName(true).equals("capture.mp4"), "the video file is capture.mp4");
        check(CameraCapture.action(false).equals("android.media.action.IMAGE_CAPTURE"), "a photo captures an image");
        check(CameraCapture.action(true).equals("android.media.action.VIDEO_CAPTURE"), "a video captures video");

        // The provider owns one fixed authority and exactly two paths; anything else is refused.
        check(CaptureProvider.AUTHORITY.equals("moe.saltcute.messenger.rs.capture"), "the authority is fixed");
        check(CaptureProvider.pathFor(false).equals("photo"), "a photo path is photo");
        check(CaptureProvider.pathFor(true).equals("video"), "a video path is video");
        check(CaptureProvider.knownPath(CaptureProvider.pathFor(false)), "the photo path is known");
        check(CaptureProvider.knownPath(CaptureProvider.pathFor(true)), "the video path is known");
        check(!CaptureProvider.knownPath(null), "a null path is refused");
        check(!CaptureProvider.knownPath(""), "an empty path is refused");
        check(!CaptureProvider.knownPath("other"), "an unknown path is refused");
        check(!CaptureProvider.knownPath("PHOTO"), "paths are case-sensitive");
        check(!CaptureProvider.knownPath("../secret"), "traversal is refused");
        check(!CaptureProvider.knownPath("photo/../secret"), "embedded traversal is refused");
        check(!CaptureProvider.knownPath("/photo"), "an absolute path is refused");

        String authority = CaptureProvider.AUTHORITY;
        for (boolean video : new boolean[]{true,false}) {
            String label = CaptureProvider.pathFor(video);
            java.net.URI uri = java.net.URI.create("content://" + authority + "/" + label);
            check(label.equals(CaptureProvider.capturePath(uri.getScheme(),uri.getRawAuthority(),uri.getRawPath(),
                    uri.getRawQuery(),uri.getRawFragment())), "generated camera URI round-trip");
        }
        for (String bad : new String[]{null,"photo","//photo","/photo/","/%70hoto","/photo%2fvideo","/../photo","/else"}) {
            check(CaptureProvider.capturePath("content",authority,bad,null,null)==null,"unexpected capture path");
        }
        check(CaptureProvider.capturePath("https",authority,"/photo",null,null)==null, "wrong scheme");
        check(CaptureProvider.capturePath("content","other","/photo",null,null)==null, "wrong provider");
        check(CaptureProvider.capturePath("content",authority,"/photo","x",null)==null, "query rejected");
        check(CaptureProvider.capturePath("content",authority,"/photo",null,"x")==null, "fragment rejected");
        for (String bad : new String[]{null,"","war","wrong","ra","wa"}) check(CaptureProvider.fileMode(bad)<0,"invalid file mode");
        for (String mode : new String[]{"w","wt","rw","rwt"}) {
            int flags=CaptureProvider.fileMode(mode);
            check((flags & android.os.ParcelFileDescriptor.MODE_CREATE)!=0,"camera may create its output");
        }
        System.out.println("CameraCaptureTest passed");
    }
}