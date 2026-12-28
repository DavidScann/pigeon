package org.messengpui.nativeapp;

import android.app.Activity;
import android.content.ComponentCallbacks2;
import android.content.res.Configuration;
import android.os.Handler;
import android.os.Looper;
import android.view.View;

/**
 * Lets go of pictures nobody looks at once the app has been away, or its last chat closed, for a while. The service
 * keeps the process, so nothing else would. A short look at another app or at the list costs nothing.
 */
final class AwayMemory implements ComponentCallbacks2 {
    /** Longer than most people are gone between two looks: reading pictures again costs more than keeping them. */
    static final long AFTER_MS = 5 * 60_000;

    private final Activity activity;
    private final Runnable release, releaseChat;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable due = this::due, left = this::left;

    AwayMemory(Activity activity, Runnable release, Runnable releaseChat) {
        this.activity = activity;
        this.release = release;
        this.releaseChat = releaseChat;
        activity.getApplicationContext().registerComponentCallbacks(this);
    }

    void dispose() {
        main.removeCallbacks(due);
        main.removeCallbacks(left);
        activity.getApplicationContext().unregisterComponentCallbacks(this);
    }

    @Override public void onTrimMemory(int level) {
        if (level != TRIM_MEMORY_UI_HIDDEN) return;
        main.removeCallbacks(due);
        main.postDelayed(due, AFTER_MS);
    }

    /** The chat on screen was closed. Opening one within the time keeps everything. */
    void closed() {
        main.removeCallbacks(left);
        main.postDelayed(left, AFTER_MS);
    }

    void opened() { main.removeCallbacks(left); }

    private void left() {
        releaseChat.run();
        collect();
    }

    private void due() {
        // Back since.
        if (activity.getWindow().getDecorView().getWindowVisibility() == View.VISIBLE) return;
        release.run();
        collect();
    }

    static void collect() {
        // Android collects by itself only once a process may be slow, which one with a service never is,
        // and an idle screen allocates too little to make it.
        Thread collect = new Thread(() -> {
            Runtime.getRuntime().gc();
            // A closed window lets go of its pictures only as it is finalized.
            System.runFinalization();
            Runtime.getRuntime().gc();
        }, "away-memory");
        collect.setPriority(Thread.MIN_PRIORITY);
        collect.start();
    }

    @Override public void onConfigurationChanged(Configuration next) { }

    @Override public void onLowMemory() { }
}
