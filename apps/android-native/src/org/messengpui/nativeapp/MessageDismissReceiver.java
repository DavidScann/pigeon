package org.messengpui.nativeapp;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** An explicit, private, one-shot callback. Never starts sync or opens the inbox. */
public final class MessageDismissReceiver extends BroadcastReceiver {
    static final String TOKEN = "notification_token";

    @Override public void onReceive(Context context, Intent intent) {
        if (intent != null) MessageNotifier.dismissed(context, intent.getStringExtra(TOKEN));
    }
}
