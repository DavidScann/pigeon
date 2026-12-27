package org.messengpui.nativeapp;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioDeviceCallback;
import android.media.AudioDeviceInfo;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import java.util.ArrayList;
import java.util.List;

/**
 * Where a call is heard and heard from: the phone's earpiece, its speaker, or a headset. A headset is used as soon
 * as it is there, also in the middle of a call, until another place is chosen.
 */
final class CallAudio {
    enum Kind { PHONE, SPEAKER, HEADSET, BLUETOOTH }

    /** One place to choose. */
    static final class Place {
        final Kind kind;
        final String name;
        /** Android's number of the device, new each time it connects. */
        final int id;
        Place(Kind kind, String name, int id) { this.kind = kind; this.name = name; this.id = id; }
    }

    /** Sets a place again that the browser took: it chooses one by itself when a call's sound begins. */
    private static final int AGAIN = 6;

    private final AudioManager manager;
    private final Runnable changed;
    private boolean aloud;
    private final AudioFocusRequest focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
            .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()).build();
    private final AudioDeviceCallback devices = new AudioDeviceCallback() {
        @Override public void onAudioDevicesAdded(AudioDeviceInfo[] added) { look(); }
        @Override public void onAudioDevicesRemoved(AudioDeviceInfo[] removed) { look(); }
    };
    private List<Place> places = new ArrayList<>();
    private Place now;
    private int again;
    private Object taken;

    /**
     * @param aloud whether the speaker is used where there is no headset, as in a video call
     * @param changed runs when the places or the one in use are others than before
     */
    CallAudio(Context context, boolean aloud, Runnable changed) {
        manager = context.getSystemService(AudioManager.class);
        this.aloud = aloud;
        this.changed = changed;
    }

    void begin() {
        manager.requestAudioFocus(focus);
        manager.setMode(AudioManager.MODE_IN_COMMUNICATION);
        look();
        manager.registerAudioDeviceCallback(devices, new Handler(Looper.getMainLooper()));
        watch();
    }

    private void watch() {
        if (Build.VERSION.SDK_INT < 31) return;
        AudioManager.OnCommunicationDeviceChangedListener listener = device -> {
            if (now == null || device == null || device.getId() == now.id || again <= 0) return;
            again--;
            set(now);
        };
        taken = listener;
        manager.addOnCommunicationDeviceChangedListener(new Handler(Looper.getMainLooper())::post, listener);
    }

    /** The places there are now, the phone's own last. */
    List<Place> places() { return places; }

    /** The one in use, or null on a device with none. */
    Place now() { return now; }

    void choose(Place place) {
        now = place;
        again = AGAIN;
        set(place);
        changed.run();
    }

    /** Pictures came to the call or went: one looks at the phone then, and does not hold it to the ear. */
    void aloud(boolean on) {
        if (aloud == on) return;
        aloud = on;
        if (now == null || headset(now)) return;
        for (Place place : places) if (place.kind == (on ? Kind.SPEAKER : Kind.PHONE) && place.id != now.id) { choose(place); return; }
    }

    private void look() {
        List<Place> found = new ArrayList<>();
        for (AudioDeviceInfo device : found()) {
            Kind kind = kind(device.getType());
            if (kind != null) found.add(new Place(kind, kind == Kind.BLUETOOTH ? String.valueOf(device.getProductName()).trim() : "", device.getId()));
        }
        found = ordered(found);
        Place next = next(places, now, found, aloud);
        places = found;
        if (next == null) { now = null; changed.run(); } else if (now == null || next.id != now.id) choose(next); else changed.run();
    }

    private List<AudioDeviceInfo> found() {
        return Build.VERSION.SDK_INT >= 31 ? manager.getAvailableCommunicationDevices()
                : java.util.Arrays.asList(manager.getDevices(AudioManager.GET_DEVICES_OUTPUTS));
    }

    static Kind kind(int type) {
        switch (type) {
            case AudioDeviceInfo.TYPE_BUILTIN_EARPIECE: return Kind.PHONE;
            case AudioDeviceInfo.TYPE_BUILTIN_SPEAKER: return Kind.SPEAKER;
            case AudioDeviceInfo.TYPE_WIRED_HEADSET: case AudioDeviceInfo.TYPE_WIRED_HEADPHONES: case AudioDeviceInfo.TYPE_USB_HEADSET: return Kind.HEADSET;
            case AudioDeviceInfo.TYPE_BLUETOOTH_SCO: case AudioDeviceInfo.TYPE_BLE_HEADSET: case AudioDeviceInfo.TYPE_HEARING_AID: return Kind.BLUETOOTH;
            default: return null;
        }
    }

    /** Headsets first. The phone itself is there once, and so is a headset that connects in two ways. */
    static List<Place> ordered(List<Place> found) {
        List<Place> all = new ArrayList<>();
        for (Kind kind : new Kind[]{Kind.BLUETOOTH, Kind.HEADSET, Kind.PHONE, Kind.SPEAKER}) for (Place place : found) {
            boolean known = place.kind != kind;
            for (Place one : all) known |= one.kind == kind && one.name.equals(place.name);
            if (!known) all.add(place);
        }
        return all;
    }

    /** Where the call goes on when the places change: to a headset that is new, else where it is while that is there. */
    static Place next(List<Place> before, Place now, List<Place> after, boolean aloud) {
        for (Place place : after) if (headset(place)) {
            boolean known = false;
            for (Place one : before) known |= one.id == place.id;
            if (!known) return place;
        }
        if (now != null) for (Place place : after) if (place.id == now.id) return place;
        for (Place place : after) if (headset(place)) return place;
        for (Place place : after) if (place.kind == (aloud ? Kind.SPEAKER : Kind.PHONE)) return place;
        return after.isEmpty() ? null : after.get(0);
    }

    static boolean headset(Place place) { return place.kind == Kind.BLUETOOTH || place.kind == Kind.HEADSET; }

    @SuppressWarnings("deprecation") // The only way before Android 12.
    private void set(Place place) {
        if (Build.VERSION.SDK_INT >= 31) {
            for (AudioDeviceInfo device : manager.getAvailableCommunicationDevices())
                if (device.getId() == place.id) manager.setCommunicationDevice(device);
            return;
        }
        boolean bluetooth = place.kind == Kind.BLUETOOTH;
        if (bluetooth) manager.startBluetoothSco(); else manager.stopBluetoothSco();
        manager.setBluetoothScoOn(bluetooth);
        manager.setSpeakerphoneOn(place.kind == Kind.SPEAKER);
    }

    @SuppressWarnings("deprecation")
    void end() {
        manager.unregisterAudioDeviceCallback(devices);
        now = null;
        if (Build.VERSION.SDK_INT >= 31) {
            if (taken != null) manager.removeOnCommunicationDeviceChangedListener((AudioManager.OnCommunicationDeviceChangedListener) taken);
            manager.clearCommunicationDevice();
        } else {
            manager.stopBluetoothSco();
            manager.setBluetoothScoOn(false);
            manager.setSpeakerphoneOn(false);
        }
        manager.setMode(AudioManager.MODE_NORMAL);
        manager.abandonAudioFocusRequest(focus);
    }
}
