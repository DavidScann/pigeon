package org.messengpui.nativeapp;

import android.media.AudioDeviceInfo;
import java.util.Arrays;
import java.util.List;
import org.messengpui.nativeapp.CallAudio.Kind;
import org.messengpui.nativeapp.CallAudio.Place;

/** Where a call is heard as headsets come and go. */
public final class CallAudioTest {
    private static int checks;

    private static void goes(Place to, List<Place> before, Place now, List<Place> after, boolean aloud, String label) {
        Place next = CallAudio.next(before, now, after, aloud);
        if (next != to) throw new AssertionError(label + ": " + (next == null ? "nowhere" : next.kind + " " + next.id));
        checks++;
    }

    public static void main(String[] args) {
        Place ear = new Place(Kind.PHONE, "", 1), loud = new Place(Kind.SPEAKER, "", 2), wire = new Place(Kind.HEADSET, "", 3),
                buds = new Place(Kind.BLUETOOTH, "Buds", 4), same = new Place(Kind.BLUETOOTH, "Buds", 5), car = new Place(Kind.BLUETOOTH, "Car", 6);
        List<Place> none = Arrays.asList(), own = Arrays.asList(ear, loud);
        List<Place> all = CallAudio.ordered(Arrays.asList(loud, ear, wire, buds, same, car));
        if (!all.equals(Arrays.asList(buds, car, wire, ear, loud))) throw new AssertionError("headsets first, each once");
        goes(ear, none, null, own, false, "a voice call begins at the ear");
        goes(loud, none, null, own, true, "a video call begins on the speaker");
        goes(buds, none, null, all, true, "a headset goes first in either");
        goes(loud, own, loud, own, false, "a choice stays");
        goes(buds, own, loud, Arrays.asList(buds, ear, loud), false, "a headset that connects takes the call");
        goes(ear, Arrays.asList(buds, ear, loud), ear, Arrays.asList(buds, ear, loud), false, "one that was turned down does not");
        goes(ear, Arrays.asList(buds, ear, loud), buds, own, false, "a headset that goes gives it back");
        goes(wire, Arrays.asList(buds, wire, ear), buds, Arrays.asList(wire, ear), false, "to the other headset first");
        goes(loud, none, null, Arrays.asList(loud), false, "a tablet has no earpiece");
        goes(null, own, ear, none, false, "nowhere to be heard");
        if (CallAudio.kind(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP) != null || CallAudio.kind(AudioDeviceInfo.TYPE_BLE_HEADSET) != Kind.BLUETOOTH)
            throw new AssertionError("music only is no place for a call");
        System.out.println("CallAudioTest: " + (checks + 2) + " checks passed");
    }
}
