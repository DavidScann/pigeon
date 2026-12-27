package org.messengpui.nativeapp;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioDeviceInfo;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.os.Build;

/** Where a call is heard: a headset when there is one, else the earpiece, or the speaker when asked for. */
final class CallAudio {
    private final AudioManager manager;
    private final AudioFocusRequest focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
            .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()).build();

    CallAudio(Context context) { manager = context.getSystemService(AudioManager.class); }

    void begin() {
        manager.requestAudioFocus(focus);
        manager.setMode(AudioManager.MODE_IN_COMMUNICATION);
    }

    @SuppressWarnings("deprecation") // The only way before Android 12.
    void speaker(boolean on) {
        if (Build.VERSION.SDK_INT < 31) { manager.setSpeakerphoneOn(on); return; }
        AudioDeviceInfo best = null;
        for (AudioDeviceInfo device : manager.getAvailableCommunicationDevices())
            if (best == null || rank(device.getType(), on) > rank(best.getType(), on)) best = device;
        if (best != null) manager.setCommunicationDevice(best);
    }

    static int rank(int type, boolean speaker) {
        switch (type) {
            case AudioDeviceInfo.TYPE_BUILTIN_SPEAKER: return speaker ? 9 : 1;
            case AudioDeviceInfo.TYPE_BUILTIN_EARPIECE: return 2;
            case AudioDeviceInfo.TYPE_WIRED_HEADSET: case AudioDeviceInfo.TYPE_WIRED_HEADPHONES: case AudioDeviceInfo.TYPE_USB_HEADSET: return 5;
            case AudioDeviceInfo.TYPE_BLUETOOTH_SCO: case AudioDeviceInfo.TYPE_BLE_HEADSET: case AudioDeviceInfo.TYPE_HEARING_AID: return 4;
            default: return 0;
        }
    }

    @SuppressWarnings("deprecation")
    void end() {
        if (Build.VERSION.SDK_INT >= 31) manager.clearCommunicationDevice(); else manager.setSpeakerphoneOn(false);
        manager.setMode(AudioManager.MODE_NORMAL);
        manager.abandonAudioFocusRequest(focus);
    }
}
