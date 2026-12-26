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

/**
 * A note as it is seen: a slip of paper over a picture, in the color of its song and moving with it. With a song and
 * words the song is over the picture and the words are on a second paper under it. Main thread.
 */
final class NoteStage extends LinearLayout {
    private static final float TILT = -2;

    /** The words, over the picture until a song takes that place. */
    private final LinearLayout words;
    private final LinearLayout record;
    final SongMark mark;
    private final Activity activity;
    private final Palette palette;
    private final NotePaper wordsPaper, recordPaper;
    private final Halo halo;
    private final View face;
    private final FrameLayout under;
    private boolean moved;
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
        float density = activity.getResources().getDisplayMetrics().density;
        wordsPaper = new NotePaper(palette, density, tint);
        recordPaper = new NotePaper(palette, density, tint);
        record = slip(recordPaper);
        words = slip(wordsPaper);
        under = new FrameLayout(activity);
        under.setClipChildren(false);
        halo = new Halo(activity);
        under.addView(halo, new FrameLayout.LayoutParams(dp(184), dp(184), Gravity.CENTER));
        under.addView(face, new FrameLayout.LayoutParams(dp(112), dp(112), Gravity.CENTER));
        LayoutParams below = new LayoutParams(dp(184), dp(152));
        below.topMargin = -dp(12);
        addView(under, below);
    }

    private LinearLayout slip(NotePaper sheet) {
        LinearLayout slip = new LinearLayout(activity);
        slip.setGravity(Gravity.CENTER);
        // Room for the fold beside the tail, however short the words are.
        slip.setMinimumWidth(dp(112));
        slip.setBackground(sheet);
        slip.setRotation(TILT);
        // The tail lies over the halo.
        slip.setTranslationZ(1);
        slip.setVisibility(GONE);
        addView(slip, new LayoutParams(-2, -2));
        return slip;
    }

    void words(View what) {
        words.addView(what, new LayoutParams(-2, -2));
        words.setVisibility(VISIBLE);
        place();
    }

    private boolean both() { return record.getVisibility() == VISIBLE && words.getVisibility() == VISIBLE; }

    /** Turns the paper with the words to the side of the picture it is on. */
    private void place() {
        boolean below = both();
        LayoutParams at = (LayoutParams) words.getLayoutParams();
        int margin = below ? -dp(12) : 0;
        if (at.topMargin == margin) return;
        at.topMargin = margin;
        words.setLayoutParams(at);
        wordsPaper.under(below);
        // Set anew, as a view asks for the padding only then.
        words.setBackground(null);
        words.setBackground(wordsPaper);
        words.setRotation(rest(words));
        moved = isLaidOut();
    }

    private float rest(View paper) { return paper == words && both() ? -TILT : TILT; }

    /** The words move without leaving the view, so that a box they are written in keeps its focus and keyboard. */
    @Override protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
        int was = words.getTop(), y = getPaddingTop();
        for (View one : both() ? new View[] {record, under, words} : new View[] {record, words, under}) {
            if (one.getVisibility() == GONE) continue;
            y += ((LayoutParams) one.getLayoutParams()).topMargin;
            int x = (right - left - one.getMeasuredWidth()) / 2;
            one.layout(x, y, x + one.getMeasuredWidth(), y + one.getMeasuredHeight());
            y += one.getMeasuredHeight();
        }
        if (!moved) return;
        moved = false;
        words.setTranslationY(was - words.getTop());
        words.animate().translationY(0).setStartDelay(0).setDuration(Spring.CALM.lasts).setInterpolator(Spring.CALM);
    }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    /** Lets everything around it be drawn over its own edges, as it moves past them. */
    static void unclipped(ViewGroup... around) {
        for (ViewGroup one : around) {
            one.setClipChildren(false);
            one.setClipToPadding(false);
        }
    }

    /** Puts a song over the picture, or with no title takes it off. {@code end} stands after it, or is null. */
    LinearLayout song(String title, String artist, View end) {
        record.removeAllViews();
        hear(null);
        record.setVisibility(title.isEmpty() ? GONE : VISIBLE);
        place();
        if (title.isEmpty()) return null;
        LinearLayout tune = new LinearLayout(activity) {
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
        record.addView(tune, new LayoutParams(-2, -2));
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
        wordsPaper.tint(color);
        recordPaper.tint(color);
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

    /** The picture lands first and what is said after it. */
    void enter() {
        face.setScaleX(0.8f);
        face.setScaleY(0.8f);
        face.animate().scaleX(1).scaleY(1).setDuration(Spring.CALM.lasts).setInterpolator(Spring.CALM);
        enter(record, 80);
        enter(words, both() ? 140 : 80);
    }

    private void enter(View paper, int after) {
        paper.setAlpha(0);
        paper.setScaleX(0.5f);
        paper.setScaleY(0.5f);
        paper.setRotation(rest(paper) * -3);
        paper.post(() -> {
            hang(paper);
            paper.animate().alpha(1).scaleX(1).scaleY(1).rotation(rest(paper)).setStartDelay(after)
                    .setDuration(Spring.LIVELY.lasts).setInterpolator(Spring.LIVELY);
        });
    }

    /** It turns about its tail. */
    private void hang(View paper) {
        paper.setPivotX(paper.getWidth() / 2f);
        paper.setPivotY(paper == words && both() ? 0 : paper.getHeight());
    }

    /** A small nod of the paper over the picture, for something that was done to it. */
    void nod() {
        View paper = record.getVisibility() == VISIBLE ? record : words;
        hang(paper);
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
