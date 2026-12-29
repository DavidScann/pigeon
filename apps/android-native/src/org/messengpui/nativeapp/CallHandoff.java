package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.widget.Toast;
import java.io.File;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONObject;

/**
 * Starts a call: one in an encrypted chat, and the voice call of an ordinary group, on {@link CallActivity}, any other
 * by opening Meta's Messenger on the right chat, which it says first.
 *
 * <p>Which link forms Messenger honors is NOT established by any reference in this repository.
 * They are tried in order and the next one is used when nothing handles the previous one:
 * <ol>
 * <li>{@code fb-messenger://user/<id>}: the installed Messenger declares a VIEW filter for the
 *     {@code fb-messenger} scheme with any host (read from its installed package),
 *     so it accepts this link. That {@code user/<id>} lands on the chat, not the home screen, is a guess.</li>
 * <li>{@code https://m.me/<id>}: that package also claims the {@code m.me} host. Documented
 *     by Meta for pages and profiles; a guess for a personal id.</li>
 * <li>The package's launch intent: opens Messenger on its own last screen, never wrong, never on the chat.</li>
 * <li>The Play Store page, when Messenger is not installed.</li>
 * </ol>
 */
final class CallHandoff {
    static final String MESSENGER = "com.facebook.orca";
    /** How the handoff ended, for the message the person sees. */
    enum Result { CHAT, APP, STORE, FAILED }

    private CallHandoff() {}

    /** Link forms for a chat with this account id, best first. Empty unless the id is plain digits. */
    static List<String> links(String peer) {
        List<String> found = new ArrayList<>();
        if (peer == null || peer.isEmpty() || peer.length() > 24) return found;
        for (int i = 0; i < peer.length(); i++) if (peer.charAt(i) < '0' || peer.charAt(i) > '9') return found;
        found.add("fb-messenger://user/" + peer);
        found.add("https://m.me/" + peer);
        return found;
    }

    /** Opens Messenger on the chat with {@code peer} if it can, else the app, else its store page. */
    static Result open(Context context, String peer) {
        for (String link : links(peer)) {
            if (start(context, new Intent(Intent.ACTION_VIEW, Uri.parse(link)).setPackage(MESSENGER))) return Result.CHAT;
        }
        Intent launch = MessageNotifier.official(context);
        if (launch != null && start(context, launch)) return Result.APP;
        if (start(context, new Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=" + MESSENGER)))
                || start(context, new Intent(Intent.ACTION_VIEW, Uri.parse("https://play.google.com/store/apps/details?id=" + MESSENGER))))
            return Result.STORE;
        return Result.FAILED;
    }

    private static boolean start(Context context, Intent intent) {
        try {
            if (!(context instanceof Activity)) intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            context.startActivity(intent);
            return true;
        } catch (ActivityNotFoundException | SecurityException unavailable) {
            return false;
        }
    }

    static String message(Result result) {
        switch (result) {
            case CHAT: return "Opened Messenger. Check the chat before calling.";
            case APP: return "Opened Messenger. Find this chat there to call.";
            case STORE: return "Messenger is not installed. Opened its store page.";
            default: return "Could not open Messenger";
        }
    }

    /** The peer of a one-to-one thread, or null for a group, an unknown thread or an unreadable inbox. */
    static String peerOf(Context context, String account, String thread) {
        JSONObject target = target(context, account, thread);
        return target.optBoolean("ok") && !target.isNull("peer") ? target.optString("peer") : null;
    }

    /** Whether this is the account's encrypted chat with itself, where nobody can be called. Not on the main thread. */
    static boolean itself(Context context, String account, String thread) {
        return target(context, account, thread).optBoolean("itself");
    }

    /** What {@link NativeCalls#targetNative} says, or nothing when it can't be read. */
    private static JSONObject target(Context context, String account, String thread) {
        try {
            File inbox = new File(context.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite");
            return new JSONObject(NativeCalls.targetNative(inbox.getAbsolutePath(), account, thread));
        } catch (Exception | LinkageError unreadable) {
            return new JSONObject();
        }
    }

    /**
     * The header call and video buttons. A call in an encrypted chat and the voice call of an ordinary group are made
     * here; the others are offered to Messenger.
     */
    static void call(Activity activity, String account, String thread, boolean video) {
        if (thread == null) return;
        new Thread(() -> {
            JSONObject target = target(activity, account, thread);
            // The inbox is out of reach for a moment while the app starts.
            for (int again = 0; again < 8 && !target.optBoolean("ok"); again++) {
                android.os.SystemClock.sleep(250);
                target = target(activity, account, thread);
            }
            Intent own = target.optBoolean("encrypted") && !target.isNull("peer")
                    ? CallActivity.intent(activity, account, thread, target.optString("peer"), target.isNull("title") ? null : target.optString("title"), video)
                    : group(activity, account, thread, video);
            activity.runOnUiThread(() -> {
                if (activity.isFinishing() || activity.isDestroyed()) return;
                if (own == null) confirm(activity, account, thread, video); else activity.startActivity(own);
            });
        }, "call-target").start();
    }

    /** The call of a group that is made here, or null for any other chat or key. Reads the inbox. */
    private static Intent group(Context context, String account, String thread, boolean video) {
        try {
            String inbox = new File(context.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getAbsolutePath();
            if (!CallParty.goes(ChatManageFlow.Chat.parse(NativeChatManager.infoNative(inbox, account, thread)), video)) return null;
            // As over the chat. The id stands for a group that nothing names.
            String name = NativeInbox.chatHeadingNative(inbox, account, thread);
            return CallActivity.group(context, account, thread, thread.equals(name) ? null : name);
        } catch (RuntimeException | LinkageError unreadable) { return null; }
    }

    /** Says what will happen, then opens Messenger on this chat. */
    static void confirm(Activity activity, String account, String thread, boolean video) {
        if (thread == null) return;
        new ChatQuestion(activity)
                .setTitle(video ? "Video call in Messenger" : "Call in Messenger")
                .setMessage("Open Meta’s Messenger and check the chat there. You’ll still need to start the call.")
                .setPositiveButton("Open Messenger", (dialog, which) -> new Thread(() -> {
                    String peer = peerOf(activity, account, thread);
                    activity.runOnUiThread(() -> {
                        if (activity.isFinishing() || activity.isDestroyed()) return;
                        Toast.makeText(activity, message(open(activity, peer)), Toast.LENGTH_SHORT).show();
                    });
                }, "call-handoff").start())
                .setNegativeButton("Cancel", null)
                .show();
    }
}
