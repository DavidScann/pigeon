package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.NotificationManager;
import android.os.Bundle;

/**
 * Target of the incoming-call notification's "Open Messenger" action and tap. It records the tap so
 * the call is not reported as missed, takes the ringing notification down and opens Meta's Messenger
 * on the caller's chat. It shows nothing.
 */
public final class CallOpenActivity extends Activity {
    static final String EXTRA_TOKEN = "call_token", EXTRA_PEER = "call_peer";

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        String token = getIntent().getStringExtra(EXTRA_TOKEN);
        String peer = getIntent().getStringExtra(EXTRA_PEER);
        MessengerSyncService.callHandled(token);
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager != null) manager.cancel(MessageNotifier.CALL_ID);
        CallHandoff.open(this, peer);
        finish();
    }
}
