package org.messengpui.nativeapp;

/** Pure rules of inline previews and the profile-picture cache. */
public final class ChatMediaTest {
    private static int checks;

    private static void check(boolean condition, String name) {
        checks++;
        if (!condition) throw new AssertionError(name);
    }

    private static boolean same(int[] actual, int w, int h) { return actual[0] == w && actual[1] == h; }

    public static void main(String[] args) {
        // Cache keys: one account's directory and one conversation's file, never the raw id.
        check("avatars-100000000000001".equals(ChatMedia.avatarDirectory("100000000000001")), "account directory");
        check("avatars-___".equals(ChatMedia.avatarDirectory("../")) && ChatMedia.avatarDirectory(null).equals("avatars-"),
                "account directory cannot escape the cache");
        String key = ChatMedia.avatarKey("12345");
        check(key.length() == 64 && key.matches("[0-9a-f]+") && key.equals(ChatMedia.avatarKey("12345"))
                && !key.equals(ChatMedia.avatarKey("12346")) && !key.contains("12345"), "thread key is a hash");
        check(ChatMedia.avatarKey("").equals("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"), "SHA-256 of empty");

        // Time to live: fresh below 24 hours, stale at 24 hours, a file from the future is stale.
        long now = 1_700_000_000_000L, day = 24L * 60 * 60 * 1000;
        check(!ChatMedia.avatarStale(now - 1, now) && !ChatMedia.avatarStale(now - day + 1, now), "recent picture is fresh");
        check(ChatMedia.avatarStale(now - day, now) && ChatMedia.avatarStale(now - 3 * day, now), "old picture is stale");
        check(ChatMedia.avatarStale(now + 1, now) && ChatMedia.avatarStale(0, now), "future or missing date is stale");

        // Failed requests wait before the next one.
        check(ChatMedia.retryAllowed(null, now) && !ChatMedia.retryAllowed(now - 1000, now)
                && ChatMedia.retryAllowed(now - ChatMedia.RETRY_MS, now) && ChatMedia.retryAllowed(now + 5, now), "retry delay");

        // Which kinds draw a picture, and which load by themselves.
        check(ChatMedia.hasPreview(NativeInbox.KIND_IMAGE) && ChatMedia.hasPreview(NativeInbox.KIND_STICKER)
                && ChatMedia.hasPreview(NativeInbox.KIND_VIDEO) && !ChatMedia.hasPreview(NativeInbox.KIND_TEXT)
                && !ChatMedia.hasPreview(NativeInbox.KIND_DOCUMENT) && !ChatMedia.hasPreview(NativeInbox.KIND_VOICE), "preview kinds");
        check(ChatMedia.loadsFull(NativeInbox.KIND_IMAGE) && ChatMedia.loadsFull(NativeInbox.KIND_STICKER)
                && !ChatMedia.loadsFull(NativeInbox.KIND_VIDEO), "a video is never fetched on its own");

        check(!ChatMedia.canPreview(NativeInbox.KIND_IMAGE, false, 0, null, now), "no empty preview when offline");
        check(ChatMedia.canPreview(NativeInbox.KIND_IMAGE, true, 0, null, now), "cached preview works offline");
        check(!ChatMedia.canPreview(NativeInbox.KIND_STICKER, false, 5, now - 10, now), "recent failure uses a tappable text fallback");
        check(ChatMedia.canPreview(NativeInbox.KIND_IMAGE, true, 5, now, now), "a failed full image keeps the cached thumbnail");
        ChatMedia.RecentFailures misses = new ChatMedia.RecentFailures();
        for (int i=0; i<700; i++) misses.put("m"+i, now);
        check(misses.size()==ChatMedia.RecentFailures.LIMIT && !misses.containsKey("m0") && misses.containsKey("m699"), "history cannot grow the miss cache");

        // Aspect boxes.
        int[] wide = {4, 3};
        check(same(ScreenParts.box(400, 300, 260, 320, 56, wide), 260, 195), "landscape fits the width");
        check(same(ScreenParts.box(300, 600, 260, 320, 56, wide), 160, 320), "portrait fits the height");
        check(same(ScreenParts.box(100, 100, 260, 320, 56, wide), 260, 260), "small pictures scale up to the box");
        check(same(ScreenParts.box(1000, 10, 260, 320, 56, wide), 260, 56), "very flat pictures keep a minimum side");
        check(same(ScreenParts.box(0, 0, 260, 320, 56, wide), 260, 195), "unknown size uses the fallback ratio");
        check(same(ScreenParts.box(-5, 7, 120, 120, 56, new int[]{1, 1}), 120, 120), "bad size uses the fallback");
        check(Math.abs(ScreenParts.box(1920, 1080, 260, 320, 56, wide)[0] * 9 - ScreenParts.box(1920, 1080, 260, 320, 56, wide)[1] * 16) <= 16,
                "video keeps its ratio");
        check(ChatMedia.defaultSize(NativeInbox.KIND_STICKER)[0] == 1 && ChatMedia.defaultSize(NativeInbox.KIND_VIDEO)[0] == 16
                && ChatMedia.defaultSize(NativeInbox.KIND_IMAGE)[0] == 4, "default shapes");

        check("0:00".equals(ChatPlayer.clock(-1)) && "0:10".equals(ChatPlayer.clock(10999))
                && "3:07".equals(ChatPlayer.clock(187000)) && "60:00".equals(ChatPlayer.clock(3600000)),
                "playback time and duration");
        check(ChatPlayer.clamp(7, 90) == 7 && ChatPlayer.clamp(-1, 80) == 0
                && ChatPlayer.clamp(6, -1) == 0 && ChatPlayer.clamp(95, 90) == 90, "seek bounds");
        // Decoder step.
        check(ChatMedia.sampleSize(720, 540, 720) == 1 && ChatMedia.sampleSize(1440, 1000, 720) == 2
                && ChatMedia.sampleSize(4000, 3000, 720) == 4 && ChatMedia.sampleSize(100, 100, 720) == 1, "sample size");
        System.out.println("ChatMediaTest: " + checks + " assertions passed");
    }
}
