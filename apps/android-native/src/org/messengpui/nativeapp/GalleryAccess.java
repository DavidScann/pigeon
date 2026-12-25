package org.messengpui.nativeapp;

import java.util.function.Predicate;

/**
 * What the app may read of the phone's photos and videos, by Android version, and what the attach sheet says
 * about it. No Android types: permission names are written out so that a host test can drive it.
 */
final class GalleryAccess {
    /** ALL: the grid shows the gallery. SELECTED: only what the person picked, from Android 14. */
    enum State { NONE, SELECTED, ALL }

    static final String STORAGE = "android.permission.READ_EXTERNAL_STORAGE";
    static final String IMAGES = "android.permission.READ_MEDIA_IMAGES";
    static final String VIDEO = "android.permission.READ_MEDIA_VIDEO";
    static final String PICKED = "android.permission.READ_MEDIA_VISUAL_USER_SELECTED";

    static final String SHOW = "Show recent photos here";
    static final String SHOW_NOTE = "Android asks first";
    static final String REFUSED_NOTE = "Not allowed. Android's picker under Photos & videos still works.";
    /** The reference app's own words. */
    static final String SELECTED_NOTE = "You've given Messenger-rs access to a selected number of photos and videos.";
    static final String SELECT_MORE = "Select more photos";

    private GalleryAccess() {}

    /** What one tap asks for. Android 14 needs the third to offer "selected photos" properly. */
    static String[] wanted(int sdk) {
        if (sdk >= 34) return new String[]{IMAGES, VIDEO, PICKED};
        if (sdk >= 33) return new String[]{IMAGES, VIDEO};
        return new String[]{STORAGE};
    }

    static State of(int sdk, Predicate<String> granted) {
        if (sdk < 33) return granted.test(STORAGE) ? State.ALL : State.NONE;
        if (granted.test(IMAGES) || granted.test(VIDEO)) return State.ALL;
        return sdk >= 34 && granted.test(PICKED) ? State.SELECTED : State.NONE;
    }

    /**
     * Whether a tap on the row has to go to Android's settings: the person refused before and Android will not
     * show its question again.
     */
    static boolean settingsOnly(boolean refused, boolean wouldExplain) { return refused && !wouldExplain; }
}
