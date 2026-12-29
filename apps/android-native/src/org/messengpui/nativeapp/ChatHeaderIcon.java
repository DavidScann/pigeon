package org.messengpui.nativeapp;

import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.view.View;
import android.widget.TextView;

/** Small vector actions keep space for names and photos at narrow widths.
 * The accessible button label and click handling belong to the TextView. */
final class ChatHeaderIcon extends Drawable {
    enum Icon { BACK, FIND, PHONE, VIDEO, MORE, ATTACH, FACE, MIC, SEND, BELL, BELL_OFF, COMPOSE, CHEVRON, KEYBOARD, CAMERA, PHOTOS, FILE, STICKER,
            SETTINGS, REQUESTS, SPAM, ARCHIVE, MOON, PREVIEW, SEEN, SIGNAL, DATA, LOG_OUT, LOCK, PERSON, BLOCK, CODE, PIN, CHATS, MENU, MIC_OFF, SPEAKER, HANG_UP, CALL_MISSED, BLUETOOTH, HEADSET, TICK, FLIP,
            PUSHPIN, UNPIN, UNARCHIVE, PEOPLE, BUBBLE, MAIL, MAIL_OPEN, INFO, RESTRICT, TRASH }
    private final Icon icon;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private final int color;
    private boolean pressed;

    static void apply(TextView button, Icon icon, int size) {
        button.setTooltipText(button.getContentDescription());
        if (button.getText().length()!=0) button.setText("");
        button.setPadding(0,0,0,0);
        android.view.ViewGroup.LayoutParams params = button.getLayoutParams();
        if (params.width != size || params.height != size) {
            params.width = params.height = size;
            button.setLayoutParams(params);
        }
        Drawable previous = button.getBackground();
        if (previous instanceof ChatHeaderIcon && ((ChatHeaderIcon)previous).icon == icon
                && ((ChatHeaderIcon)previous).color == button.getCurrentTextColor()) return;
        button.setBackground(new ChatHeaderIcon(icon,button.getCurrentTextColor()));
    }

    /** The same drawing for a place that is not a button of its own. */
    static Drawable drawable(Icon icon, int color) { return new ChatHeaderIcon(icon, color); }

    static void clear(TextView button) {
        if (button.getBackground() instanceof ChatHeaderIcon) button.setBackground(null);
        button.setTooltipText(button.getContentDescription());
    }

    private ChatHeaderIcon(Icon icon, int color) {
        this.icon = icon;
        this.color = color;
        paint.setColor(color);
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeJoin(Paint.Join.ROUND);
        paint.setStrokeWidth(2.25f);
        if (icon == Icon.BACK) {
            path.moveTo(20,12); path.lineTo(4,12);
            path.moveTo(11,5); path.lineTo(4,12); path.lineTo(11,19);
            setAutoMirrored(true);
        } else if (icon == Icon.CHATS) {
            // A round speech bubble with its tail at the lower left.
            path.addArc(2.5f,3,21.5f,19.5f,150,330);
            path.lineTo(3.5f,21.5f); path.close();
        } else if (icon == Icon.MENU) {
            for (int y=6; y<=18; y+=6) { path.moveTo(3.5f,y); path.lineTo(20.5f,y); }
        } else if (icon == Icon.MIC || icon == Icon.MIC_OFF) {
            path.addRoundRect(8,1,16,15,4,4, Path.Direction.CW);
        } else if (icon == Icon.SEND) {
            path.moveTo(2,3);
            path.quadTo(1.4f,1.5f,3.2f,2.2f);
            path.lineTo(22,11);
            path.quadTo(24,12,22,13);
            path.lineTo(3.2f,21.8f);
            path.quadTo(1.4f,22.5f,2,21);
            path.lineTo(4,13.2f); path.lineTo(15.8f,12); path.lineTo(4,10.8f);
            path.close();
            setAutoMirrored(true);
        } else if (icon == Icon.SPEAKER) {
            path.moveTo(3,9.5f); path.lineTo(6.5f,9.5f); path.lineTo(11.5f,5); path.lineTo(11.5f,19); path.lineTo(6.5f,14.5f); path.lineTo(3,14.5f);
            path.close();
        } else if (icon == Icon.PHONE || icon == Icon.HANG_UP || icon == Icon.CALL_MISSED) {
            path.moveTo(7.1f,2.7f);
            path.quadTo(6.3f,1.6f,4.7f,2.6f);
            path.cubicTo(1.5f,4.6f,1.4f,8.9f,7.8f,15.6f);
            path.cubicTo(13.2f,21.3f,18.6f,23.3f,21.3f,19.3f);
            path.quadTo(22.4f,17.7f,20.8f,16.7f);
            path.lineTo(16.8f,14.2f);
            path.quadTo(16,13.7f,15.1f,14.5f);
            path.lineTo(13.4f,16);
            path.quadTo(9.8f,14.2f,7.6f,10.4f);
            path.lineTo(9.3f,8.7f);
            path.quadTo(10,7.9f,9.3f,6.7f);
            path.close();
        } else if (icon == Icon.VIDEO) {
            path.addRoundRect(1,5,16,19,3,3, Path.Direction.CW);
            path.moveTo(17.5f,9); path.lineTo(22.5f,6); path.lineTo(22.5f,18); path.lineTo(17.5f,15); path.close();
        } else if (icon == Icon.BELL || icon == Icon.BELL_OFF) {
            path.moveTo(6.5f,17); path.lineTo(6.5f,10);
            path.cubicTo(6.5f,6.7f,8.9f,4.3f,12,4.3f);
            path.cubicTo(15.1f,4.3f,17.5f,6.7f,17.5f,10);
            path.lineTo(17.5f,17);
            path.moveTo(4.5f,17); path.lineTo(19.5f,17);
            path.moveTo(10.3f,20.6f); path.quadTo(12,22.2f,13.7f,20.6f);
            path.moveTo(12,2.6f); path.lineTo(12,4.3f);
            if (icon == Icon.BELL_OFF) { path.moveTo(3.5f,3.5f); path.lineTo(20.5f,20.5f); }
        } else if (icon == Icon.COMPOSE) {
            path.moveTo(11,4.5f); path.lineTo(6,4.5f);
            path.quadTo(3.5f,4.5f,3.5f,7); path.lineTo(3.5f,18);
            path.quadTo(3.5f,20.5f,6,20.5f); path.lineTo(17,20.5f);
            path.quadTo(19.5f,20.5f,19.5f,18); path.lineTo(19.5f,13);
            path.moveTo(9,15); path.lineTo(10,11.5f); path.lineTo(18.2f,3.3f);
            path.lineTo(20.7f,5.8f); path.lineTo(12.5f,14); path.close();
        } else if (icon == Icon.CHEVRON) {
            path.moveTo(9,5); path.lineTo(16,12); path.lineTo(9,19);
            setAutoMirrored(true);
        } else if (icon == Icon.KEYBOARD) {
            path.addRoundRect(2,5.5f,22,18.5f,2.5f,2.5f, Path.Direction.CW);
            for (int x=6; x<=18; x+=4) { path.moveTo(x,9.5f); path.lineTo(x+.1f,9.5f); }
            for (int x=6; x<=18; x+=4) { path.moveTo(x,12.5f); path.lineTo(x+.1f,12.5f); }
            path.moveTo(8,15.5f); path.lineTo(16,15.5f);
        } else if (icon == Icon.CAMERA) {
            path.addRoundRect(2.5f,7,21.5f,20,2.5f,2.5f, Path.Direction.CW);
            path.moveTo(8,7); path.lineTo(9.5f,4); path.lineTo(14.5f,4); path.lineTo(16,7);
            path.addCircle(12,13.5f,3.6f, Path.Direction.CW);
        } else if (icon == Icon.PHOTOS) {
            path.addRoundRect(3,3,21,21,3,3, Path.Direction.CW);
            path.moveTo(4,18); path.lineTo(9.5f,12); path.lineTo(14,16.5f); path.lineTo(17,14); path.lineTo(20.5f,17.5f);
            path.addCircle(15.5f,8.5f,1.6f, Path.Direction.CW);
        } else if (icon == Icon.FILE) {
            path.moveTo(5,3); path.lineTo(14,3); path.lineTo(19,8); path.lineTo(19,21); path.lineTo(5,21); path.close();
            path.moveTo(14,3); path.lineTo(14,8); path.lineTo(19,8);
        } else if (icon == Icon.STICKER) {
            path.moveTo(13,3.5f); path.cubicTo(7.5f,3,3,7,3,12); path.cubicTo(3,17,7,21,12,21);
            path.cubicTo(12,15.5f,15.5f,12,21,12); path.cubicTo(20.6f,7.5f,17.3f,4,13,3.5f);
            path.moveTo(21,12); path.lineTo(12,21);
        } else if (icon == Icon.SETTINGS) {
            // A gear: eight teeth around a hub.
            for (int tooth = 0; tooth < 8; tooth++) {
                double turn = Math.PI / 4 * tooth;
                float[] radius = {7.6f, 10, 10, 7.6f};
                double[] offset = {-0.3, -0.19, 0.19, 0.3};
                for (int corner = 0; corner < 4; corner++) {
                    float x = 12 + (float) (radius[corner] * Math.cos(turn + offset[corner]));
                    float y = 12 + (float) (radius[corner] * Math.sin(turn + offset[corner]));
                    if (tooth == 0 && corner == 0) path.moveTo(x, y); else path.lineTo(x, y);
                }
            }
            path.close();
            path.addCircle(12,12,3.2f, Path.Direction.CW);
        } else if (icon == Icon.REQUESTS) {
            path.addRoundRect(3,4,21,17,6,6, Path.Direction.CW);
            path.moveTo(7,16.5f); path.lineTo(6,21); path.lineTo(11,17);
            path.moveTo(12,7.5f); path.lineTo(12,13.5f);
            path.moveTo(9,10.5f); path.lineTo(15,10.5f);
        } else if (icon == Icon.SPAM) {
            path.moveTo(12,3); path.lineTo(22,20.5f); path.lineTo(2,20.5f); path.close();
            path.moveTo(12,9.5f); path.lineTo(12,14.5f);
            path.moveTo(12,17.5f); path.lineTo(12.1f,17.5f);
        } else if (icon == Icon.ARCHIVE || icon == Icon.UNARCHIVE) {
            path.addRoundRect(3,4,21,9,1.5f,1.5f, Path.Direction.CW);
            path.moveTo(4.5f,9); path.lineTo(4.5f,20); path.lineTo(19.5f,20); path.lineTo(19.5f,9);
            if (icon == Icon.ARCHIVE) { path.moveTo(9.5f,13); path.lineTo(14.5f,13); }
            else { path.moveTo(12,17.5f); path.lineTo(12,12.3f); path.moveTo(9.4f,14.6f); path.lineTo(12,12); path.lineTo(14.6f,14.6f); }
        } else if (icon == Icon.MOON) {
            path.moveTo(20,14.5f);
            path.cubicTo(13,17.5f,6.5f,11,9.5f,4);
            path.cubicTo(5,5.5f,2.8f,10,4,14.5f);
            path.cubicTo(6,21.5f,16.5f,22,20,14.5f);
            path.close();
        } else if (icon == Icon.PREVIEW) {
            path.addRoundRect(3,4,21,17,6,6, Path.Direction.CW);
            path.moveTo(7,16.5f); path.lineTo(6,21); path.lineTo(11,17);
            path.moveTo(8,9); path.lineTo(16,9);
            path.moveTo(8,12.5f); path.lineTo(13,12.5f);
        } else if (icon == Icon.SEEN) {
            path.moveTo(2.5f,13); path.lineTo(7,17.5f); path.lineTo(16.5f,7);
            path.moveTo(12,16); path.lineTo(13.5f,17.5f); path.lineTo(21.5f,8.5f);
        } else if (icon == Icon.SIGNAL) {
            path.moveTo(3,9.5f); path.quadTo(12,1.5f,21,9.5f);
            path.moveTo(6.5f,13.5f); path.quadTo(12,8.5f,17.5f,13.5f);
            path.moveTo(10,17); path.quadTo(12,15.2f,14,17);
            path.moveTo(12,20); path.lineTo(12.1f,20);
        } else if (icon == Icon.DATA) {
            path.moveTo(8,20); path.lineTo(8,4);
            path.moveTo(4,8); path.lineTo(8,4); path.lineTo(12,8);
            path.moveTo(16,4); path.lineTo(16,20);
            path.moveTo(12,16); path.lineTo(16,20); path.lineTo(20,16);
        } else if (icon == Icon.LOCK) {
            path.addRoundRect(4.5f,10.5f,19.5f,21,2.5f,2.5f, Path.Direction.CW);
            path.moveTo(8,10.5f); path.lineTo(8,7.5f); path.cubicTo(8,2.5f,16,2.5f,16,7.5f); path.lineTo(16,10.5f);
        } else if (icon == Icon.PERSON) {
            path.addCircle(12,8,4.5f, Path.Direction.CW);
            path.moveTo(3.5f,21); path.cubicTo(4,13.5f,20,13.5f,20.5f,21); path.close();
        } else if (icon == Icon.PIN) {
            path.moveTo(12,21.5f); path.cubicTo(7,15.5f,4.5f,12.5f,4.5f,9.5f);
            path.cubicTo(4.5f,5.4f,7.9f,2.5f,12,2.5f); path.cubicTo(16.1f,2.5f,19.5f,5.4f,19.5f,9.5f);
            path.cubicTo(19.5f,12.5f,17,15.5f,12,21.5f); path.close();
            path.addCircle(12,9.5f,2.6f, Path.Direction.CW);
        } else if (icon == Icon.BLOCK) {
            path.addCircle(12,12,9.4f, Path.Direction.CW);
            path.moveTo(5.4f,5.4f); path.lineTo(18.6f,18.6f);
        } else if (icon == Icon.CODE) {
            path.addRoundRect(3,3,10,10,1.5f,1.5f, Path.Direction.CW);
            path.addRoundRect(14,3,21,10,1.5f,1.5f, Path.Direction.CW);
            path.addRoundRect(3,14,10,21,1.5f,1.5f, Path.Direction.CW);
            path.moveTo(14,14); path.lineTo(17.5f,14); path.lineTo(17.5f,17.5f);
            path.moveTo(21,14); path.lineTo(21,14.1f);
            path.moveTo(14,18); path.lineTo(14,21);
            path.moveTo(17.5f,21); path.lineTo(21,21); path.lineTo(21,18);
        } else if (icon == Icon.BLUETOOTH) {
            path.moveTo(6.5f,7); path.lineTo(17.5f,17); path.lineTo(12,22); path.lineTo(12,2); path.lineTo(17.5f,7); path.lineTo(6.5f,17);
        } else if (icon == Icon.FLIP) {
            // Two arrows around, one after the other.
            path.addArc(4,4,20,20,200,130);
            path.moveTo(19.6f,3.6f); path.lineTo(19.2f,8.6f); path.lineTo(14.2f,8.2f);
            path.addArc(4,4,20,20,20,130);
            path.moveTo(4.4f,20.4f); path.lineTo(4.8f,15.4f); path.lineTo(9.8f,15.8f);
        } else if (icon == Icon.TICK) {
            path.moveTo(5,12.5f); path.lineTo(10,17.5f); path.lineTo(19,7);
        } else if (icon == Icon.HEADSET) {
            path.moveTo(4,14.5f); path.lineTo(4,12); path.cubicTo(4,1.3f,20,1.3f,20,12); path.lineTo(20,14.5f);
            path.addRoundRect(3,13,7,20,1.5f,1.5f, Path.Direction.CW);
            path.addRoundRect(17,13,21,20,1.5f,1.5f, Path.Direction.CW);
        } else if (icon == Icon.PUSHPIN || icon == Icon.UNPIN) {
            path.moveTo(8.5f,3); path.lineTo(15.5f,3); path.lineTo(14.5f,10);
            path.lineTo(18,14.5f); path.lineTo(6,14.5f); path.lineTo(9.5f,10); path.close();
            path.moveTo(12,14.5f); path.lineTo(12,21.5f);
            if (icon == Icon.UNPIN) { path.moveTo(3.5f,3.5f); path.lineTo(20.5f,20.5f); }
        } else if (icon == Icon.PEOPLE) {
            path.addCircle(9,8.5f,3.6f, Path.Direction.CW);
            path.moveTo(2.5f,19.5f); path.cubicTo(3,12.8f,15,12.8f,15.5f,19.5f); path.close();
            path.moveTo(15.5f,5.2f); path.cubicTo(19.8f,5.4f,19.8f,11.6f,15.8f,11.9f);
            path.moveTo(18,14.6f); path.quadTo(21,15.8f,21.5f,19.5f); path.lineTo(18.8f,19.5f);
        } else if (icon == Icon.BUBBLE) {
            // A round picture and the smaller one Android sets at its foot.
            path.addArc(2.5f,2.5f,18.5f,18.5f,75,300);
            path.addCircle(17.8f,17.8f,3.4f, Path.Direction.CW);
        } else if (icon == Icon.MAIL) {
            path.addRoundRect(2.5f,5,21.5f,19,2.5f,2.5f, Path.Direction.CW);
            path.moveTo(3.5f,7); path.lineTo(12,13.5f); path.lineTo(20.5f,7);
        } else if (icon == Icon.MAIL_OPEN) {
            path.moveTo(3,9.5f); path.lineTo(12,3.5f); path.lineTo(21,9.5f); path.lineTo(21,20.5f); path.lineTo(3,20.5f); path.close();
            path.moveTo(3.5f,10); path.lineTo(12,15.5f); path.lineTo(20.5f,10);
        } else if (icon == Icon.INFO) {
            path.addCircle(12,12,9.4f, Path.Direction.CW);
            path.moveTo(12,11); path.lineTo(12,16.8f);
            path.moveTo(12,7.4f); path.lineTo(12.1f,7.4f);
        } else if (icon == Icon.RESTRICT) {
            path.addCircle(12,12,9.4f, Path.Direction.CW);
            path.moveTo(7.5f,12); path.lineTo(16.5f,12);
        } else if (icon == Icon.TRASH) {
            path.moveTo(4,6.5f); path.lineTo(20,6.5f);
            path.moveTo(9,6.5f); path.lineTo(9,3.5f); path.lineTo(15,3.5f); path.lineTo(15,6.5f);
            path.moveTo(6,6.5f); path.lineTo(7,21); path.lineTo(17,21); path.lineTo(18,6.5f);
        } else if (icon == Icon.LOG_OUT) {
            path.moveTo(14,4); path.lineTo(5,4); path.lineTo(5,20); path.lineTo(14,20);
            path.moveTo(10,12); path.lineTo(21,12);
            path.moveTo(17,8); path.lineTo(21,12); path.lineTo(17,16);
            setAutoMirrored(true);
        }
    }

    @Override public boolean isStateful() { return true; }
    @Override protected boolean onStateChange(int[] states) {
        boolean active = false;
        for (int state : states) if (state == android.R.attr.state_pressed || state == android.R.attr.state_focused) active = true;
        if (active == pressed) return false;
        pressed = active;
        invalidateSelf();
        return true;
    }

    @Override public void draw(Canvas canvas) {
        Rect b = getBounds();
        int save = canvas.save();
        canvas.translate(b.exactCenterX(), b.exactCenterY());
        float scale = Math.min(b.width(),b.height())/48f;
        canvas.scale(scale,scale);
        paint.setStyle(Paint.Style.FILL);
        if (pressed) {
            int alpha = paint.getAlpha();
            paint.setAlpha(alpha/6);
            canvas.drawCircle(0,0,20,paint);
            paint.setAlpha(alpha);
        }
        if ((icon == Icon.BACK || icon == Icon.SEND || icon == Icon.CHEVRON || icon == Icon.LOG_OUT) && getLayoutDirection()==View.LAYOUT_DIRECTION_RTL) canvas.scale(-1,1);
        canvas.translate(-12,-12);
        if (icon == Icon.FIND) {
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawCircle(10.3f,10.3f,6.9f,paint);
            canvas.drawLine(15.5f,15.5f,21,21,paint);
        } else if (icon == Icon.MIC || icon == Icon.MIC_OFF) {
            canvas.drawPath(path,paint);
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawArc(4,4,20,19,0,180,false,paint);
            canvas.drawLine(12,19,12,22,paint);
            if (icon == Icon.MIC_OFF) canvas.drawLine(3,2.5f,21,20.5f,paint);
        } else if (icon == Icon.SPEAKER) {
            canvas.drawPath(path,paint);
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawArc(10,8.5f,17,15.5f,-50,100,false,paint);
            canvas.drawArc(8,5,22,19,-50,100,false,paint);
        } else if (icon == Icon.CALL_MISSED) {
            canvas.drawPath(path,paint);
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawLine(15,3.5f,21,9.5f,paint);
            canvas.drawLine(21,3.5f,15,9.5f,paint);
        } else if (icon == Icon.HANG_UP) {
            canvas.rotate(135,12,12);
            canvas.drawPath(path,paint);
        } else if (icon == Icon.ATTACH) {
            canvas.drawCircle(12,12,10.4f,paint);
            paint.setColor(Palette.LIGHT.inkOn(color));
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawLine(7,12,17,12,paint);
            canvas.drawLine(12,7,12,17,paint);
            paint.setColor(color);
        } else if (icon == Icon.FACE) {
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawCircle(12,12,9.4f,paint);
            canvas.drawArc(7.5f,7.8f,16.5f,16.8f,28,124,false,paint);
            paint.setStyle(Paint.Style.FILL);
            canvas.drawCircle(8.6f,9.5f,1.3f,paint);
            canvas.drawCircle(15.4f,9.5f,1.3f,paint);
        } else if (icon == Icon.MORE) {
            for (int x=5; x<=19; x+=7) canvas.drawCircle(x,12,2.2f,paint);
        } else {
            if (icon!=Icon.SEND && icon!=Icon.PHONE && icon!=Icon.VIDEO)
                paint.setStyle(Paint.Style.STROKE);
            canvas.drawPath(path,paint);
        }
        canvas.restoreToCount(save);
    }

    @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); invalidateSelf(); }
    @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); invalidateSelf(); }
    @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
}
