package org.messengpui.nativeapp;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.location.Location;
import android.location.LocationListener;
import android.location.LocationManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.provider.Settings;
import java.util.function.BiConsumer;
import java.util.function.Consumer;

/**
 * The phone's side of {@link LocationShare}: Android's permission, its own {@link LocationManager} (no Play
 * services, no request of ours) and the dialogs. One per chat screen; nothing of a position is kept here.
 */
final class LocationPrompt implements LocationShare.Host {
    /** Code for {@code onRequestPermissionsResult}. */
    static final int REQUEST = 78;

    private final Activity activity;
    /** Reads the open chat's name for the question; the answer comes on the main thread. */
    private final BiConsumer<String, Consumer<String>> heading;
    private final Consumer<String> note;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final LocationShare share = new LocationShare(this);
    private NativeSendBar bar;
    private String thread;
    private long opened;
    private AlertDialog box;
    private LocationListener listener;
    private Runnable tick;
    /** Counts what was shown or taken down, so that a late chat name opens nothing. */
    private long shown;

    LocationPrompt(Activity activity, BiConsumer<String, Consumer<String>> heading, Consumer<String> note) {
        this.activity = activity;
        this.heading = heading;
        this.note = note;
    }

    void start(String thread, NativeSendBar bar, long opened) {
        share.end();
        this.thread = thread;
        this.bar = bar;
        this.opened = opened;
        share.start();
    }

    /** Android's answer. An interrupted request has no results and ends without a word. */
    void permissionResult(int[] results) {
        if (results.length == 0) {
            share.end();
            return;
        }
        boolean granted = false;
        for (int result : results) granted |= result == PackageManager.PERMISSION_GRANTED;
        share.permission(granted);
    }

    void paused() { share.paused(); }

    void end() { share.end(); }

    @Override public boolean chatOpen() {
        return bar != null && !activity.isFinishing() && !activity.isDestroyed() && bar.holds(thread, opened);
    }

    private boolean granted(String permission) {
        return activity.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
    }

    @Override public boolean permitted() {
        return granted(Manifest.permission.ACCESS_COARSE_LOCATION) || granted(Manifest.permission.ACCESS_FINE_LOCATION);
    }

    @Override public void askPermission() {
        // Both, so that Android offers the person the choice of an approximate position.
        try {
            activity.requestPermissions(new String[]{Manifest.permission.ACCESS_FINE_LOCATION,
                    Manifest.permission.ACCESS_COARSE_LOCATION}, REQUEST);
        } catch (RuntimeException unavailable) {
            share.end();
            note.accept("Could not ask for location access");
        }
    }

    private LocationManager manager() { return activity.getSystemService(LocationManager.class); }

    /** The phone's own sources. Which of them answer depends on the permission and the Android version. */
    private static String[] providers() {
        return Build.VERSION.SDK_INT >= 31
                ? new String[]{LocationManager.FUSED_PROVIDER, LocationManager.GPS_PROVIDER, LocationManager.NETWORK_PROVIDER}
                : new String[]{LocationManager.GPS_PROVIDER, LocationManager.NETWORK_PROVIDER};
    }

    @Override public boolean locationOn() {
        LocationManager manager = manager();
        if (manager == null) return false;
        if (Build.VERSION.SDK_INT >= 28) return manager.isLocationEnabled();
        for (String provider : providers()) if (enabled(manager, provider)) return true;
        return false;
    }

    private static boolean enabled(LocationManager manager, String provider) {
        try { return manager.isProviderEnabled(provider); }
        catch (RuntimeException unknown) { return false; }
    }

    @Override public boolean listen() {
        unlisten();
        LocationManager manager = manager();
        if (manager == null) return false;
        LocationListener mine = new LocationListener() {
            @Override public void onLocationChanged(Location location) {
                if (listener != this || location == null) return;
                long age = (SystemClock.elapsedRealtimeNanos() - location.getElapsedRealtimeNanos()) / 1_000_000L;
                share.position(location.getLatitude(), location.getLongitude(), location.hasAccuracy(),
                        location.getAccuracy(), age);
            }
            // Android 8 to 10 call these without a default of their own.
            @Override public void onStatusChanged(String provider, int status, Bundle extras) { }
            @Override public void onProviderEnabled(String provider) { }
            @Override public void onProviderDisabled(String provider) { }
        };
        listener = mine;
        boolean any = false;
        for (String provider : providers()) {
            if (!enabled(manager, provider)) continue;
            try {
                manager.requestLocationUpdates(provider, 0, 0, mine, Looper.getMainLooper());
                any = true;
            } catch (RuntimeException refused) {
                // GPS needs the precise permission before Android 12.
            }
        }
        return any;
    }

    @Override public void unlisten() {
        LocationListener mine = listener;
        listener = null;
        LocationManager manager = manager();
        if (mine != null && manager != null) manager.removeUpdates(mine);
    }

    @Override public void tickLater(Runnable next) {
        noTick();
        tick = next;
        main.postDelayed(next, LocationShare.TICK_MS);
    }

    @Override public void noTick() {
        if (tick != null) main.removeCallbacks(tick);
        tick = null;
    }

    @Override public long nowMs() { return SystemClock.elapsedRealtime(); }

    private void show(AlertDialog next) {
        if (box != null) box.dismiss();
        box = null;
        if (activity.isFinishing() || activity.isDestroyed()) return;
        box = next;
        next.show();
    }

    @Override public void showWaiting() {
        ++shown;
        AlertDialog next = new ChatQuestion(activity).setMessage(LocationShare.WAITING)
                .setNegativeButton(LocationShare.CANCEL, (dialog, which) -> share.end()).create();
        next.setOnCancelListener(dialog -> share.end());
        show(next);
    }

    @Override public void showQuestion(LocationShare.Fix fix) {
        long mine = ++shown;
        heading.accept(thread, name -> {
            // The question may have ended while the name was read.
            if (mine != shown || !share.asking() || !chatOpen()) return;
            AlertDialog next = new ChatQuestion(activity).setTitle(LocationShare.QUESTION)
                    .setMessage(LocationShare.question(name, fix))
                    .setPositiveButton(LocationShare.SEND, null)
                    .setNegativeButton(LocationShare.CANCEL, (dialog, which) -> share.end())
                    .setNeutralButton(LocationShare.OPEN_MAPS, null)
                    .create();
            next.setOnCancelListener(dialog -> share.end());
            // Set after showing, so that neither button closes the box by itself.
            next.setOnShowListener(dialog -> {
                next.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> share.sendPressed());
                next.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener(view -> openMap(fix));
            });
            show(next);
        });
    }

    private void openMap(LocationShare.Fix fix) {
        try { activity.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(fix.geoUri()))); }
        catch (RuntimeException none) { note.accept("No maps app is available"); }
    }

    @Override public void showProblem(LocationShare.Problem problem) {
        ++shown;
        AlertDialog.Builder said = new ChatQuestion(activity).setTitle(problem.title).setMessage(problem.message)
                .setNegativeButton(LocationShare.CANCEL, null);
        // An old position is not put right by any setting.
        if (problem != LocationShare.Problem.OLD) {
            said.setPositiveButton(LocationShare.SETTINGS, (dialog, which) -> openSettings(problem));
        }
        show(said.create());
    }

    private void openSettings(LocationShare.Problem problem) {
        Intent settings = problem.appSettings
                ? new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                        Uri.fromParts("package", activity.getPackageName(), null))
                : new Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS);
        try { activity.startActivity(settings); }
        catch (RuntimeException none) { note.accept("Settings could not be opened"); }
    }

    @Override public void close() {
        ++shown;
        if (box != null && !activity.isDestroyed()) box.dismiss();
        box = null;
    }

    @Override public boolean send(LocationShare.Fix fix) {
        boolean queued = bar != null && bar.sendLocation(thread, opened, fix.latitude, fix.longitude);
        if (!queued) note.accept("Location was not sent");
        return queued;
    }
}
