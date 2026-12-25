package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.view.View;

/** A round key of the emoji, sticker and GIF panel: a line drawing of our own, on a filled chip while it is selected. */
final class PanelKey extends View {
    /**
     * Drawn on a square of 24, in the commands of {@link #path}: M, L, Q and C as in an SVG path, Z closes, and
     * O is a circle by its center and radius.
     */
    enum Icon {
        SEARCH("O 10.5 10.5 6.8 M 15.6 15.6 L 21 21"),
        CLOCK("O 12 12 9 M 12 7 L 12 12 L 15.5 14"),
        FACE("O 12 12 9 M 8 14 Q 12 18.5 16 14 M 9 9.3 L 9 9.8 M 15 9.3 L 15 9.8"),
        PAW("O 5.2 11 1.6 O 9.4 6.6 1.8 O 14.6 6.6 1.8 O 18.8 11 1.6"
                + " M 12 11.5 C 9 11.5 6 15.5 6.8 18.3 C 7.5 20.8 10.2 19.6 12 19.6 C 13.8 19.6 16.5 20.8 17.2 18.3 C 18 15.5 15 11.5 12 11.5 Z"),
        FOOD("M 7 11 L 7 21 M 4 3 L 4 8 Q 4 11 7 11 Q 10 11 10 8 L 10 3 M 7 3 L 7 7 M 17.5 21 L 17.5 3 Q 14 6 14 13.5 L 17.5 13.5"),
        BALL("O 12 12 9 M 5.5 5.8 Q 11 12 5.5 18.2 M 18.5 5.8 Q 13 12 18.5 18.2"),
        CAR("M 3 17 L 3 12.5 L 5 11 L 6.8 6.5 Q 7.2 5.5 8.3 5.5 L 15.7 5.5 Q 16.8 5.5 17.2 6.5 L 19 11 L 21 12.5 L 21 17 Z"
                + " M 5 11 L 19 11 M 6 17 L 6 19.5 M 18 17 L 18 19.5 M 7 14 L 7.4 14 M 16.6 14 L 17 14"),
        BULB("M 9 17 C 9 14.5 5.5 13 5.5 9.3 C 5.5 5.6 8.5 3 12 3 C 15.5 3 18.5 5.6 18.5 9.3 C 18.5 13 15 14.5 15 17 Z M 9.5 20.8 L 14.5 20.8"),
        SIGNS("O 7 7 3.2 M 17 3.8 L 17 10.2 M 13.8 7 L 20.2 7 M 4 14 L 10 14 L 10 20 L 4 20 Z M 17 14 L 20.5 20 L 13.5 20 Z"),
        FLAG("M 5 21 L 5 4 M 5 4.5 Q 8.5 2.5 12 4.5 Q 15.5 6.5 19 4.5 L 19 13.5 Q 15.5 15.5 12 13.5 Q 8.5 11.5 5 13.5"),
        DELETE("M 8.5 5 L 19.5 5 Q 21 5 21 6.5 L 21 17.5 Q 21 19 19.5 19 L 8.5 19 L 3 12 Z M 11.5 9.5 L 16.5 14.5 M 16.5 9.5 L 11.5 14.5"),
        STICKER("M 13 21 L 7 21 Q 3 21 3 17 L 3 7 Q 3 3 7 3 L 17 3 Q 21 3 21 7 L 21 13 Z M 13 21 L 13 17 Q 13 13 17 13 L 21 13"
                + " M 8.5 8.5 L 8.5 9 M 15 8.5 L 15 9"),
        GIF("M 6 4 L 18 4 Q 22 4 22 8 L 22 16 Q 22 20 18 20 L 6 20 Q 2 20 2 16 L 2 8 Q 2 4 6 4 Z"
                + " M 9.2 9.8 Q 5.8 8 5.8 12 Q 5.8 16 9.3 14.4 L 9.3 12.3 L 8 12.3 M 12.2 9.2 L 12.2 14.8 M 15.2 14.8 L 15.2 9.2 L 18.4 9.2 M 15.2 12 L 17.6 12"),
        STAR("M 12 3 L 14.7 8.6 L 20.8 9.4 L 16.3 13.6 L 17.5 19.7 L 12 16.7 L 6.5 19.7 L 7.7 13.6 L 3.2 9.4 L 9.3 8.6 Z"),
        TREND("M 3 17 L 9 11 L 13 15 L 21 7 M 15.5 7 L 21 7 L 21 12.5"),
        HEART("M 12 20.5 C 4 15 2.5 11.5 2.5 8.5 C 2.5 3.5 9.5 2 12 7 C 14.5 2 21.5 3.5 21.5 8.5 C 21.5 11.5 20 15 12 20.5 Z"),
        SAD("O 12 12 9 M 8 16.5 Q 12 12.5 16 16.5 M 9 9.3 L 9 9.8 M 15 9.3 L 15 9.8"),
        WAVE("M 8 13 L 8 6 M 11 11.5 L 11 3.8 M 14 11.5 L 14 4.5 M 17 12.5 L 17 7 M 17 12 L 17 15 Q 17 21 12 21 Q 8.5 21 6.5 17.5 L 3.8 13"),
        THUMB("M 7 11 L 11 3.5 Q 13.8 3.5 13.2 6.5 L 12.5 9.5 L 18.5 9.5 Q 20.8 9.5 20.4 11.8 L 19.2 18.5 Q 18.8 20.5 16.8 20.5 L 7 20.5 Z M 3.5 11 L 3.5 20.5"),
        CAKE("M 4 20.5 L 4 12.5 Q 4 11 5.5 11 L 18.5 11 Q 20 11 20 12.5 L 20 20.5 Z M 4 15.5 Q 6.7 18 9.3 15.5 Q 12 13.5 14.7 15.5 Q 17.3 18 20 15.5"
                + " M 12 11 L 12 7.5 M 12 3.8 L 12 4.2");

        final String drawing;
        Icon(String drawing) { this.drawing = drawing; }
    }

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path;
    private final int quiet, strong, chip;
    private final float density;
    private final int chipWidth;

    /** @param chipWidth how wide the chip behind a selected key is, in dp; it is 32 high */
    PanelKey(Context context, Icon icon, String name, float density, int quiet, int strong, int chip, int chipWidth) {
        super(context);
        this.quiet = quiet;
        this.strong = strong;
        this.chip = chip;
        this.density = density;
        this.chipWidth = chipWidth;
        path = path(icon.drawing);
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeJoin(Paint.Join.ROUND);
        setContentDescription(name);
        setFocusable(true);
    }

    static Path path(String drawing) {
        Path path = new Path();
        String[] parts = drawing.trim().split("\\s+");
        for (int i = 0; i < parts.length;) {
            char command = parts[i++].charAt(0);
            int count = command == 'Z' ? 0 : command == 'O' ? 3 : command == 'C' ? 6 : command == 'Q' ? 4 : 2;
            float[] at = new float[count];
            for (int k = 0; k < count; k++) at[k] = Float.parseFloat(parts[i++]);
            if (command == 'M') path.moveTo(at[0], at[1]);
            else if (command == 'L') path.lineTo(at[0], at[1]);
            else if (command == 'Q') path.quadTo(at[0], at[1], at[2], at[3]);
            else if (command == 'C') path.cubicTo(at[0], at[1], at[2], at[3], at[4], at[5]);
            else if (command == 'O') path.addCircle(at[0], at[1], at[2], Path.Direction.CW);
            else if (command == 'Z') path.close();
            else throw new IllegalArgumentException(drawing);
        }
        return path;
    }

    void select(boolean selected) {
        if (selected == isSelected()) return;
        setSelected(selected);
        invalidate();
    }

    @Override protected void onDraw(Canvas canvas) {
        float x = getWidth() / 2f, y = getHeight() / 2f;
        if (isSelected()) {
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(chip);
            float across = chipWidth * density / 2, up = 16 * density;
            canvas.drawRoundRect(x - across, y - up, x + across, y + up, up, up, paint);
        }
        int save = canvas.save();
        canvas.translate(x - 11 * density, y - 11 * density);
        canvas.scale(22 * density / 24, 22 * density / 24);
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(1.9f);
        paint.setColor(isSelected() ? strong : quiet);
        canvas.drawPath(path, paint);
        canvas.restoreToCount(save);
    }

    @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
}
