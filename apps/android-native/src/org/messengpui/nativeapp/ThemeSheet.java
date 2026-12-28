package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.widget.BaseAdapter;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;

/**
 * The choice of a chat's theme, for everyone in it or on this device only: a photo, the colors of this client and
 * Messenger's themes, each drawn as a small chat. One that is tapped is shown at full size first ({@link ThemePreview}).
 */
final class ThemeSheet {
    static final String EVERYONE = "For everyone", HERE = "On this device only";
    /** How much of the screen it takes at most. */
    private static final float SHARE = 0.85f;
    private static final int TILE_DP = 124;

    interface Host {
        /** Whether a change for everyone can be made now; says why where it cannot. */
        boolean offer();
        void everyone(ChatTheme theme);
        /** Opens Android's photo picker. */
        void photo();
        /** This device's own look of the chat changed. */
        void changed();
    }

    /** One thing to choose: a color of this client, or a theme. */
    private static final class Choice {
        final String name;
        final int color;
        final ChatTheme theme;
        final ThemeLook look;
        Choice(String name, int color, ChatTheme theme, ThemeLook look) {
            this.name = name;
            this.color = color;
            this.theme = theme;
            this.look = look;
        }
    }

    private enum Kind { TABS, PHOTO, REMOVE, RESET, NOTE, HEADING, CHOICES }

    private static final class Row {
        final Kind kind;
        final String words;
        final List<Choice> choices;
        Row(Kind kind, String words, List<Choice> choices) {
            this.kind = kind;
            this.words = words;
            this.choices = choices;
        }
    }

    private final Activity activity;
    private final Palette palette;
    private final ThemeScreen themes;
    private final String thread;
    private final boolean both;
    private final String[] names;
    private final int[] colors;
    private final Host host;
    private final Dialog dialog;
    private final List<Row> rows = new ArrayList<>();
    private final LruCache<ThemeLook, Bitmap> drawn = new LruCache<>(36);
    private final BaseAdapter adapter = new Rows();
    private ThemePreview preview;
    private boolean here, asked;
    private int columns = 3;

    /** @param everyone whether the theme can be changed for everyone too */
    ThemeSheet(Activity activity, Palette palette, ThemeScreen themes, String thread, boolean everyone, String[] names,
            int[] colors, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.themes = themes;
        this.thread = thread;
        this.both = everyone;
        this.names = names;
        this.colors = colors;
        this.host = host;
        here = !everyone;
        dialog = new Dialog(activity);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        LinearLayout sheet = new LinearLayout(activity) {
            @Override protected void onMeasure(int width, int height) {
                int most = Math.round(activity.getResources().getDisplayMetrics().heightPixels * SHARE);
                super.onMeasure(width, MeasureSpec.makeMeasureSpec(Math.min(most, MeasureSpec.getMode(height) == MeasureSpec.UNSPECIFIED
                        ? most : MeasureSpec.getSize(height)), MeasureSpec.EXACTLY));
            }
        };
        sheet.setOrientation(LinearLayout.VERTICAL);
        TextView title = ScreenParts.text(activity, "Theme", 20, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        title.setPadding(dp(16), dp(20), dp(16), dp(12));
        ScreenParts.heading(title);
        sheet.addView(title, new LinearLayout.LayoutParams(-1, -2));
        ListView list = new ListView(activity) {
            @Override protected void onSizeChanged(int width, int height, int before, int old) {
                super.onSizeChanged(width, height, before, old);
                int fit = Math.max(3, (width - dp(16)) / dp(TILE_DP));
                if (width == before || fit == columns) return;
                columns = fit;
                post(ThemeSheet.this::fill);
            }
        };
        list.setDivider(null);
        list.setSelector(new android.graphics.drawable.ColorDrawable(0));
        list.setItemsCanFocus(true);
        list.setPadding(0, 0, 0, dp(16));
        list.setClipToPadding(false);
        list.setAdapter(adapter);
        sheet.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));
        dialog.setContentView(sheet);
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(MessageOverlay.raised(palette));
        float corner = dp(28);
        ground.setCornerRadii(new float[]{corner, corner, corner, corner, 0, 0, 0, 0});
        Window window = dialog.getWindow();
        LockGate.guard(window);
        window.setBackgroundDrawable(ground);
        window.setGravity(Gravity.BOTTOM);
        AttachSheet.rises(window);
        dialog.setOnDismissListener(gone -> { if (preview != null) preview.dismiss(); });
    }

    void show() {
        fill();
        dialog.show();
        Window window = dialog.getWindow();
        window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        FullScreen.underNavigation(window, palette);
        boolean listed = !themes.listed().isEmpty();
        // Themes that are shown already are not moved under a finger. The next opening has the new ones.
        themes.refresh(() -> {
            asked = true;
            if (!listed && dialog.isShowing()) fill();
        });
    }

    boolean showing() { return dialog.isShowing(); }

    void dismiss() { dialog.dismiss(); }

    private int dp(int n) { return ScreenParts.dp(activity, n); }

    private void fill() {
        rows.clear();
        if (both) rows.add(new Row(Kind.TABS, "", null));
        if (!here && themes.own(thread)) rows.add(new Row(Kind.NOTE,
                "This device has its own theme for this chat. It stays until you reset it under \u201c" + HERE + "\u201d.", null));
        boolean photo = themes.ownPhoto(thread);
        rows.add(new Row(Kind.PHOTO, photo ? "Change photo" : "Choose a photo", null));
        if (here && photo) rows.add(new Row(Kind.REMOVE, "Remove photo", null));
        if (here && themes.own(thread)) rows.add(new Row(Kind.RESET, "Reset to chat theme", null));
        if (here) {
            List<Choice> own = new ArrayList<>();
            for (int i = 0; i < names.length; i++) own.add(new Choice(names[i], colors[i], null, themes.look(colors[i])));
            add("Colors", own);
            add("Custom themes", choices(themes.unlisted()));
        }
        List<Choice> listed = choices(themes.listed());
        add("Themes", listed);
        if (listed.isEmpty()) rows.add(new Row(Kind.NOTE, asked ? "Connect to see more themes." : "Loading themes\u2026", null));
        adapter.notifyDataSetChanged();
    }

    private List<Choice> choices(List<ChatTheme> of) {
        List<Choice> made = new ArrayList<>();
        for (ChatTheme theme : of) made.add(new Choice(theme.label.isEmpty() ? "Custom" : theme.label, 0, theme, themes.look(theme)));
        return made;
    }

    private void add(String heading, List<Choice> choices) {
        if (choices.isEmpty()) return;
        rows.add(new Row(Kind.HEADING, heading, null));
        for (int i = 0; i < choices.size(); i += columns)
            rows.add(new Row(Kind.CHOICES, "", choices.subList(i, Math.min(choices.size(), i + columns))));
    }

    private boolean chosen(Choice choice) {
        if (!here) return choice.theme != null && choice.theme.id == themes.everyones(thread);
        Integer color = themes.ownColor(thread);
        return choice.theme == null ? color != null && color == choice.color : choice.theme.id == themes.ownTheme(thread);
    }

    private void open(Choice choice) {
        if (preview != null && preview.showing()) return;
        boolean everyone = !here;
        // A color goes over the photo that is there; a theme brings its own background.
        preview = new ThemePreview(activity, palette, themes, choice.look, null, choice.name,
                everyone ? "For everyone in this chat" : HERE, () -> {
            if (everyone && !chosen(choice)) {
                if (!host.offer()) return false;
                host.everyone(choice.theme);
            } else if (!everyone) {
                if (choice.theme == null) themes.wear(thread, choice.color);
                else themes.wear(thread, choice.theme);
                host.changed();
            }
            dismiss();
            return true;
        });
        preview.show();
    }

    private void change(Runnable edit) {
        edit.run();
        fill();
        host.changed();
    }

    /** A row that is tapped as a whole, with an icon before its words. */
    private View action(Row row) {
        LinearLayout line = new LinearLayout(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        line.setGravity(Gravity.CENTER_VERTICAL);
        line.setMinimumHeight(dp(56));
        line.setPadding(dp(16), dp(8), dp(16), dp(8));
        ScreenParts.touchable(line);
        line.setFocusable(true);
        // The two without an icon keep its place, so that the words stand in one line.
        View icon = new View(activity);
        if (row.kind == Kind.PHOTO) icon.setBackground(ChatHeaderIcon.drawable(ChatHeaderIcon.Icon.PHOTOS, palette.link));
        LinearLayout.LayoutParams at = new LinearLayout.LayoutParams(dp(40), dp(40));
        at.setMarginEnd(dp(12));
        line.addView(icon, at);
        LinearLayout words = new LinearLayout(activity);
        words.setOrientation(LinearLayout.VERTICAL);
        words.addView(ScreenParts.text(activity, row.words, 16, palette.ink));
        if (row.kind == Kind.PHOTO && !here) words.addView(ScreenParts.text(activity, HERE, 14, palette.muted));
        line.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        line.setOnClickListener(view -> {
            if (row.kind == Kind.PHOTO) host.photo();
            else if (row.kind == Kind.REMOVE) change(() -> themes.removePhoto(thread));
            else change(() -> themes.reset(thread));
        });
        return line;
    }

    private View tabs() {
        LinearLayout tabs = new LinearLayout(activity);
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(palette.dark ? palette.background : palette.surface);
        ground.setCornerRadius(dp(24));
        tabs.setBackground(ground);
        tabs.setPadding(dp(4), dp(4), dp(4), dp(4));
        for (boolean own : new boolean[] {false, true}) {
            TextView tab = ScreenParts.text(activity, own ? HERE : EVERYONE, 14, here == own ? palette.linkStrong : palette.muted);
            ScreenParts.inCenter(tab);
            tab.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
            tab.setMinHeight(dp(48));
            tab.setPadding(dp(8), dp(4), dp(8), dp(4));
            tab.setSelected(here == own);
            tab.setFocusable(true);
            if (here == own) {
                GradientDrawable raised = new GradientDrawable();
                raised.setColor(palette.chip);
                raised.setCornerRadius(dp(20));
                tab.setBackground(raised);
            }
            tab.setOnClickListener(view -> {
                if (here == own) return;
                here = own;
                fill();
            });
            tabs.addView(tab, new LinearLayout.LayoutParams(0, -1, 1));
        }
        LinearLayout around = new LinearLayout(activity);
        around.setPadding(dp(16), 0, dp(16), dp(8));
        around.addView(tabs, new LinearLayout.LayoutParams(-1, -2));
        return around;
    }

    private final class Rows extends BaseAdapter {
        @Override public int getCount() { return rows.size(); }
        @Override public Object getItem(int at) { return rows.get(at); }
        @Override public long getItemId(int at) { return at; }
        @Override public int getViewTypeCount() { return 2; }
        @Override public int getItemViewType(int at) { return rows.get(at).kind == Kind.CHOICES ? 0 : 1; }
        @Override public boolean areAllItemsEnabled() { return false; }
        @Override public boolean isEnabled(int at) { return false; }

        @Override public View getView(int at, View old, ViewGroup parent) {
            Row row = rows.get(at);
            switch (row.kind) {
                case TABS: return tabs();
                case HEADING: return ScreenParts.sectionHeading(activity, row.words, palette.muted);
                case NOTE:
                    TextView note = ScreenParts.text(activity, row.words, 14, palette.muted);
                    note.setPadding(dp(16), dp(8), dp(16), dp(8));
                    return note;
                case CHOICES: break;
                default: return action(row);
            }
            LinearLayout line = old instanceof LinearLayout && ((LinearLayout) old).getChildCount() == columns
                    && ((LinearLayout) old).getChildAt(0) instanceof Tile ? (LinearLayout) old : new LinearLayout(activity);
            if (line.getChildCount() == 0) {
                line.setPadding(dp(8), 0, dp(8), dp(8));
                for (int i = 0; i < columns; i++) line.addView(new Tile(activity), new LinearLayout.LayoutParams(0, -2, 1));
            }
            for (int i = 0; i < columns; i++) ((Tile) line.getChildAt(i)).bind(i < row.choices.size() ? row.choices.get(i) : null);
            return line;
        }
    }

    /** A theme as a small chat, with its name under it. */
    private final class Tile extends LinearLayout {
        private final Sample sample;
        private final TextView name;
        private Choice shown;

        Tile(Context context) {
            super(context);
            setOrientation(VERTICAL);
            setPadding(dp(4), dp(4), dp(4), dp(4));
            sample = new Sample(context, palette);
            addView(sample, new LayoutParams(-1, -2));
            name = ScreenParts.text(context, "", 13, palette.ink);
            ScreenParts.inCenter(name);
            name.setMaxLines(1);
            name.setEllipsize(TextUtils.TruncateAt.END);
            name.setPadding(dp(4), dp(4), dp(4), dp(4));
            name.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
            addView(name, new LayoutParams(-1, -2));
            setOnClickListener(view -> { if (shown != null) open(shown); });
        }

        @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }

        void bind(Choice choice) {
            shown = choice;
            setVisibility(choice == null ? INVISIBLE : VISIBLE);
            setFocusable(choice != null);
            if (choice == null) return;
            name.setText(choice.name);
            boolean on = chosen(choice);
            setSelected(on);
            setContentDescription(choice.name);
            Bitmap ready = drawn.get(choice.look);
            sample.show(choice.look, ready, on);
            if (ready != null || choice.look.picture.isEmpty()) return;
            int width = dp(112);
            themes.small(choice.look, width, Math.round(width * Sample.TALL), picture -> {
                if (picture == null) return;
                drawn.put(choice.look, picture);
                if (shown == choice) sample.show(choice.look, picture, chosen(choice));
            });
        }
    }

    /** The drawing of it: the background, a message of theirs and one of ours. */
    private static final class Sample extends View {
        static final float TALL = 1.25f;
        private final Palette palette;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
        private final RectF box = new RectF();
        private final float unit;
        private ThemeLook look;
        private Bitmap picture;
        private boolean on;

        Sample(Context context, Palette palette) {
            super(context);
            this.palette = palette;
            unit = context.getResources().getDisplayMetrics().density;
        }

        void show(ThemeLook look, Bitmap picture, boolean on) {
            this.look = look;
            this.picture = picture;
            this.on = on;
            invalidate();
        }

        @Override protected void onMeasure(int width, int height) {
            int across = MeasureSpec.getSize(width);
            setMeasuredDimension(across, Math.round(across * TALL));
        }

        @Override protected void onDraw(Canvas canvas) {
            if (look == null) return;
            float in = 5 * unit, width = getWidth() - 2 * in, height = getHeight() - 2 * in;
            box.set(in, in, in + width, in + height);
            fill(look.background.length == 0 ? new int[] {palette.background} : look.background, box);
            if (picture != null) {
                BitmapShader shader = new BitmapShader(picture, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP);
                Matrix fit = new Matrix();
                float scale = Math.max(width / picture.getWidth(), height / picture.getHeight());
                fit.setScale(scale, scale);
                fit.postTranslate(in + (width - picture.getWidth() * scale) / 2, in);
                shader.setLocalMatrix(fit);
                paint.setShader(shader);
            }
            canvas.drawRoundRect(box, 14 * unit, 14 * unit, paint);
            float high = 15 * unit, left = in + 9 * unit, right = in + width - 9 * unit, low = in + height - 9 * unit;
            box.set(left, low - 2 * high - 6 * unit, left + width * 0.45f, low - high - 6 * unit);
            fill(look.other == null ? new int[] {palette.incoming} : look.other.colors, box);
            canvas.drawRoundRect(box, high / 2, high / 2, paint);
            box.set(right - width * 0.55f, low - high, right, low);
            fill(look.own.colors, box);
            canvas.drawRoundRect(box, high / 2, high / 2, paint);
            paint.setShader(null);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(on ? 3 * unit : unit);
            paint.setColor(on ? palette.link : palette.divider);
            float edge = on ? 1.5f * unit : in;
            box.set(edge, edge, getWidth() - edge, getHeight() - edge);
            canvas.drawRoundRect(box, (on ? 17 : 14) * unit, (on ? 17 : 14) * unit, paint);
            paint.setStyle(Paint.Style.FILL);
        }

        private void fill(int[] stops, RectF of) {
            paint.setColor(stops[0]);
            paint.setShader(stops.length < 2 ? null : new LinearGradient(0, of.top, 0, of.bottom, stops, null, Shader.TileMode.CLAMP));
        }
    }
}
