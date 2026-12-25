package org.messengpui.nativeapp;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;

/** Pictures in columns of one width, each as tall as its own shape, the next one under the shortest column. */
final class GifWall extends ViewGroup {
    private final int least, gap;

    /** @param least the narrowest a column may be, in px */
    GifWall(Context context, int least, int gap) {
        super(context);
        this.least = least;
        this.gap = gap;
    }

    void add(View cell, float shape) { addView(cell, new Shape(shape)); }

    private static final class Shape extends LayoutParams {
        /** Height for width. */
        final float shape;
        int left, top;
        Shape(float shape) {
            super(MATCH_PARENT, WRAP_CONTENT);
            this.shape = shape;
        }
    }

    @Override protected void onMeasure(int widthSpec, int heightSpec) {
        int width = MeasureSpec.getSize(widthSpec);
        int columns = Math.max(2, (width - gap) / (least + gap)), each = (width - gap * (columns + 1)) / columns;
        int[] foot = new int[columns];
        java.util.Arrays.fill(foot, gap);
        for (int i = 0; i < getChildCount(); i++) {
            View cell = getChildAt(i);
            Shape place = (Shape) cell.getLayoutParams();
            int column = 0;
            for (int c = 1; c < columns; c++) if (foot[c] < foot[column]) column = c;
            int height = Math.round(each * place.shape);
            place.left = gap + column * (each + gap);
            place.top = foot[column];
            foot[column] += height + gap;
            cell.measure(MeasureSpec.makeMeasureSpec(each, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(height, MeasureSpec.EXACTLY));
        }
        int tallest = 0;
        for (int end : foot) tallest = Math.max(tallest, end);
        setMeasuredDimension(width, tallest);
    }

    @Override protected void onLayout(boolean changed, int l, int t, int r, int b) {
        for (int i = 0; i < getChildCount(); i++) {
            View cell = getChildAt(i);
            Shape place = (Shape) cell.getLayoutParams();
            cell.layout(place.left, place.top, place.left + cell.getMeasuredWidth(), place.top + cell.getMeasuredHeight());
        }
    }
}
