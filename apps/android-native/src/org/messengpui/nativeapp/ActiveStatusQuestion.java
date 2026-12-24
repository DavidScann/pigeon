package org.messengpui.nativeapp;

import android.app.AlertDialog;

/**
 * What turning Active Status off asks first. Nothing is asked of Messenger unless "Turn off" is
 * pressed. Turning it on needs no question. The caller brings the builder, which is a
 * {@link ChatQuestion} in the app so that the question stays out of screenshots under app lock.
 */
final class ActiveStatusQuestion {
    private ActiveStatusQuestion() {}

    static AlertDialog show(AlertDialog.Builder question, Runnable confirmed) {
        return question.setTitle(ActiveStatus.QUESTION_TITLE).setMessage(ActiveStatus.QUESTION_MESSAGE)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Turn off", (dialog, which) -> confirmed.run()).show();
    }
}
