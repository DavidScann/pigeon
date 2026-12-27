package org.messengpui.nativeapp;

import android.graphics.drawable.Drawable;

/** The drawings themselves need a device. */
final class ChatHeaderIcon {
    enum Icon { PHONE, VIDEO, CALL_MISSED }
    static Drawable drawable(Icon icon, int color) { return null; }
}
