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
    enum Icon { BACK, FIND, PHONE, VIDEO, MORE, ATTACH, FACE, MIC, SEND, BELL, BELL_OFF, COMPOSE, MENU, CHEVRON, KEYBOARD, CAMERA, PHOTOS, FILE, STICKER }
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
        } else if (icon == Icon.MIC) {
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
        } else if (icon == Icon.PHONE) {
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
        if ((icon == Icon.BACK || icon == Icon.SEND || icon == Icon.CHEVRON) && getLayoutDirection()==View.LAYOUT_DIRECTION_RTL) canvas.scale(-1,1);
        canvas.translate(-12,-12);
        if (icon == Icon.FIND) {
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawCircle(10.3f,10.3f,6.9f,paint);
            canvas.drawLine(15.5f,15.5f,21,21,paint);
        } else if (icon == Icon.MIC) {
            canvas.drawPath(path,paint);
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawArc(4,4,20,19,0,180,false,paint);
            canvas.drawLine(12,19,12,22,paint);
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
        } else if (icon == Icon.MENU) {
            for (int y=5; y<=19; y+=7) canvas.drawCircle(12,y,2.2f,paint);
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
