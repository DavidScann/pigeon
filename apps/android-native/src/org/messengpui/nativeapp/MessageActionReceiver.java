package org.messengpui.nativeapp;

import android.app.RemoteInput;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;

/**
 * Reply, Like and Mark as read on a message notification. Explicit and private. The work runs on the reply
 * thread and ends the broadcast quickly: it never waits for a session or for a send to finish, and it
 * never starts sync or opens a screen.
 */
public final class MessageActionReceiver extends BroadcastReceiver {
    static final String REPLY = "org.messengpui.nativeapp.REPLY", MARK_READ = "org.messengpui.nativeapp.MARK_READ",
            LIKE = "org.messengpui.nativeapp.LIKE";
    /** What Like sends. It is not read from the intent. */
    static final String LIKE_TEXT = "\uD83D\uDC4D";
    static final String LIKE_LABEL = "Like";
    static final String ACCOUNT = "account", THREAD = "thread", TOKEN = "reply_token", MESSAGE = "message",
            TEXT = "text";

    @Override public void onReceive(Context context, Intent intent) {
        if (intent == null) return;
        String account = intent.getStringExtra(ACCOUNT), thread = intent.getStringExtra(THREAD);
        if (NativeSendSetting.key(account) == null || thread == null || thread.isEmpty()) return;
        boolean reply = REPLY.equals(intent.getAction()), like = LIKE.equals(intent.getAction());
        if (!reply && !like && !MARK_READ.equals(intent.getAction())) return;
        Bundle typed = reply ? RemoteInput.getResultsFromIntent(intent) : null;
        CharSequence text = typed == null ? null : typed.getCharSequence(TEXT);
        final PendingResult broadcast = goAsync();
        Runnable done = broadcast::finish;
        if (like) NotificationReplies.like(context.getApplicationContext(), intent.getStringExtra(TOKEN),
                account, thread, intent.getStringExtra(MESSAGE), done);
        else if (reply) NotificationReplies.reply(context.getApplicationContext(), intent.getStringExtra(TOKEN),
                account, thread, text == null ? "" : text.toString(), done);
        else NotificationReplies.markRead(context.getApplicationContext(), account, thread,
                intent.getStringExtra(MESSAGE), done);
    }
}
