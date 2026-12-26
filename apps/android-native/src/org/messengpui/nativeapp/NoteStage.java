package org.messengpui.nativeapp;

import android.app.Activity;
import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

/** A note as it is seen: a slip of paper over a picture, in the color of its song and moving with it. Main thread. */
final class NoteStage extends LinearLayout {
    private static final float TILT = -2;

    /** What is written on the paper. */
    final LinearLayout paper;
    final SongMark mark;
    private final Activity activity;
    private final Palette palette;
    private final NotePaper sheet;
    private final Halo halo;
    private final View face;
    private LinearLayout tune;
    private ImageView cover;
    private int tint;

    NoteStage(Activity activity, Palette palette, int tint, View face) {
        super(activity);
        this.activity = activity;
        this.palette = palette;
        this.tint = tint;
        this.face = face;
        setOrientation(VERTICAL);
        setGravity(Gravity.CENTER_HORIZONTAL);
        setClipChildren(false);
        setClipToPadding(false);
        mark = new SongMark(activity, palette, 24);
        paper = new LinearLayout(activity);
        paper.setOrientation(VERTICAL);
        paper.setGravity(Gravity.CENTER);
        sheet = new NotePaper(palette, activity.getResources().getDisplayMetrics().density, tint);
        paper.setBackground(sheet);
        paper.setRotation(TILT);
        addView(paper, new LayoutParams(-2, -2));
        FrameLayout under = new FrameLayout(activity);
        under.setClipChildren(false);
        halo = new Halo(activity);
        under.addView(halo, new FrameLayout.LayoutParams(dp(184), dp(184), Gravity.CENTER));
        under.addView(face, new FrameLayout.LayoutParams(dp(112), dp(112), Gravity.CENTER));
        LayoutParams below = new LayoutParams(dp(184), dp(152));
        below.topMargin = -dp(12);
        addView(under, below);
        // The tail lies over the halo.
        paper.setTranslationZ(1);
    }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    /** Lets everything around it be drawn over its own edges, as it moves past them. */
    static void unclipped(ViewGroup... around) {
        for (ViewGroup one : around) {
            one.setClipChildren(false);
            one.setClipToPadding(false);
        }
    }

    /** Puts a song on the paper, or with no title takes it off. {@code end} stands after it, or is null. */
    LinearLayout song(String title, String artist, View end) {
        if (tune != null) paper.removeView(tune);
        tune = null;
        hear(null);
        if (title.isEmpty()) return null;
        tune = new LinearLayout(activity) {
            @Override public CharSequence getAccessibilityClassName() {
                return hasOnClickListeners() ? "android.widget.Button" : super.getAccessibilityClassName();
            }
        };
        tune.setGravity(Gravity.CENTER_VERTICAL);
        tune.setMinimumHeight(dp(56));
        cover = new ImageView(activity);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(10));
        ground.setColor(palette.divider);
        cover.setBackground(ground);
        cover.setClipToOutline(true);
        cover.setScaleType(ImageView.ScaleType.CENTER_CROP);
        cover.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        tune.addView(cover, new LayoutParams(dp(48), dp(48)));
        if (mark.getParent() != null) ((ViewGroup) mark.getParent()).removeView(mark);
        LayoutParams beside = new LayoutParams(dp(24), dp(24));
        beside.setMarginStart(dp(12));
        tune.addView(mark, beside);
        LinearLayout names = new LinearLayout(activity);
        names.setOrientation(VERTICAL);
        names.addView(line(title, 16, palette.ink, true));
        if (!artist.isEmpty()) names.addView(line(artist, 14, palette.muted, false));
        // As wide as it needs, which a long name may not make wider than the screen.
        LayoutParams rest = new LayoutParams(-2, -2, 1);
        rest.setMarginStart(dp(8));
        tune.addView(names, rest);
        if (end != null) tune.addView(end, new LayoutParams(dp(48), dp(48)));
        LayoutParams all = new LayoutParams(-2, -2);
        all.topMargin = paper.getChildCount() == 0 ? 0 : dp(4);
        paper.addView(tune, all);
        return tune;
    }

    private TextView line(String words, int size, int color, boolean bold) {
        TextView line = ScreenParts.text(activity, words, size, color);
        if (bold) line.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        line.setSingleLine(true);
        line.setEllipsize(TextUtils.TruncateAt.END);
        return line;
    }

    /** The cover of the song, whose color the rest takes. */
    void cover(Bitmap picture) {
        if (picture == null || cover == null) return;
        cover.setImageBitmap(picture);
        cover.setAlpha(0f);
        cover.animate().alpha(1).setDuration(150);
        Bitmap few = Bitmap.createScaledBitmap(picture, 12, 12, true);
        int[] colors = new int[144];
        few.getPixels(colors, 0, 12, 0, 0, 12, 12);
        tint(color(colors, tint));
    }

    void tint(int color) {
        tint = color;
        sheet.tint(color);
        halo.invalidate();
    }

    /** The mean of {@code colors}, the vivid ones counting most, made clear enough to be seen on light and dark. */
    static int color(int[] colors, int otherwise) {
        float red = 0, green = 0, blue = 0, all = 0;
        for (int color : colors) {
            int r = color >> 16 & 255, g = color >> 8 & 255, b = color & 255;
            float vivid = Math.max(r, Math.max(g, b)) - Math.min(r, Math.min(g, b));
            vivid *= vivid;
            red += r * vivid;
            green += g * vivid;
            blue += b * vivid;
            all += vivid;
        }
        // A grey cover has no color to give.
        if (all < colors.length * 24f * 24f) return otherwise;
        red /= all;
        green /= all;
        blue /= all;
        float most = Math.max(red, Math.max(green, blue)), lift = Math.max(1, 190 / Math.max(1, most));
        return 0xff000000 | Math.min(255, Math.round(red * lift)) << 16 | Math.min(255, Math.round(green * lift)) << 8 | Math.min(255, Math.round(blue * lift));
    }

    /** What is heard this moment, by {@link SongBands}; null is silence. The rings go with the bass. */
    void hear(float[] bands) {
        halo.to(bands == null ? 0 : bands[0]);
        mark.hear(bands);
    }

    /** The picture lands first and the paper after it. */
    void enter() {
        face.setScaleX(0.8f);
        face.setScaleY(0.8f);
        face.animate().scaleX(1).scaleY(1).setDuration(Spring.CALM.lasts).setInterpolator(Spring.CALM);
        paper.setAlpha(0);
        paper.setScaleX(0.5f);
        paper.setScaleY(0.5f);
        paper.setRotation(6);
        paper.post(() -> {
            paper.setPivotX(paper.getWidth() / 2f);
            paper.setPivotY(paper.getHeight());
            paper.animate().alpha(1).scaleX(1).scaleY(1).rotation(TILT).setStartDelay(80)
                    .setDuration(Spring.LIVELY.lasts).setInterpolator(Spring.LIVELY);
        });
    }

    /** A small nod of the paper, for something that was done to it. */
    void nod() {
        paper.setPivotX(paper.getWidth() / 2f);
        paper.setPivotY(paper.getHeight());
        paper.animate().cancel();
        paper.setAlpha(1);
        paper.setScaleX(0.94f);
        paper.setScaleY(0.94f);
        paper.setRotation(TILT + 3);
        paper.animate().scaleX(1).scaleY(1).rotation(TILT).setStartDelay(0).setDuration(Spring.LIVELY.lasts).setInterpolator(Spring.LIVELY);
    }

    /** Two rings of color behind the picture that open with the sound. */
    private final class Halo extends View {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private float wanted, near, far;

        Halo(Context context) {
            super(context);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void to(float level) {
            // It stands still for those who turned motion off.
            wanted = ValueAnimator.areAnimatorsEnabled() ? Math.max(0, Math.min(1, level)) : 0;
            invalidate();
        }

        @Override protected void onDraw(Canvas canvas) {
            near += (wanted - near) * (wanted > near ? 0.35f : 0.12f);
            far += (wanted - far) * (wanted > far ? 0.14f : 0.06f);
            float middle = getWidth() / 2f, least = dp(56);
            paint.setColor(Color.argb(40, Color.red(tint), Color.green(tint), Color.blue(tint)));
            canvas.drawCircle(middle, middle, least + dp(8) + dp(26) * far, paint);
            paint.setColor(Color.argb(90, Color.red(tint), Color.green(tint), Color.blue(tint)));
            canvas.drawCircle(middle, middle, least + dp(4) + dp(16) * near, paint);
            if (Math.abs(wanted - near) > 0.01f || Math.abs(wanted - far) > 0.01f) postInvalidateOnAnimation();
        }
    }
}
