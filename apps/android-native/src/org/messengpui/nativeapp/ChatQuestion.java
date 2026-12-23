package org.messengpui.nativeapp;

import android.app.AlertDialog;
import android.content.Context;

/** A question that can name a person or show a file, kept out of screenshots while app lock is on. */
class ChatQuestion extends AlertDialog.Builder {
    ChatQuestion(Context context) { super(context); }

    @Override public AlertDialog create() {
        AlertDialog made = super.create();
        LockGate.guard(made.getWindow());
        return made;
    }
}
