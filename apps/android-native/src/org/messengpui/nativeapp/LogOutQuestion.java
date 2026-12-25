package org.messengpui.nativeapp;

import android.app.AlertDialog;
import android.content.Context;

/**
 * What Log out asks first, saying what {@code WebSessionStatusActivity.signOut} removes from this
 * phone and what it leaves. Nothing happens unless "Log out" is pressed.
 */
final class LogOutQuestion {
    static final String TITLE = "Log out?";
    static final String MESSAGE = "Removed from this phone: your sign-in, unsent drafts, the keys for encrypted "
            + "chats, chat colors, quick reactions, recent emoji and stickers, mutes, notification choices and "
            + "saved pictures. Allow sending goes back to on, and read receipts to off.\n\n"
            + "Saved messages stay on this phone and show again if you log in to the same account. Photos, "
            + "videos, voice messages and files in end-to-end encrypted chats will no longer open.\n\n"
            + "If encrypted chats are on, this phone is also removed from your Messenger devices when "
            + "Messenger can be reached.";

    private LogOutQuestion() {}

    static AlertDialog show(Context context, Runnable confirmed) {
        return new AlertDialog.Builder(context).setTitle(TITLE).setMessage(MESSAGE)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Log out", (dialog, which) -> confirmed.run()).show();
    }
}
