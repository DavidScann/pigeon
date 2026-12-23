package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.drawable.GradientDrawable;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import java.util.ArrayList;
import java.util.List;

/**
 * The screen that crops, turns, draws on and writes on one photo before it is sent. Everything it does has a
 * button; a finger on the picture also draws, moves the frame of a cut and moves words being placed. What is
 * done is kept in the {@link PhotoDraft}, so a turn of the phone loses none of it.
 */
final class PhotoEditor {
    interface Host {
        /** Done: what is on screen is what should be sent. The editor stays until it is closed. */
        void done();
        /** Left without keeping what was done in it. */
        void left();
    }

    /** How far one press moves an edge of the frame or the words, as a fraction of what is seen. */
    private static final float NUDGE = 0.05f;
    private static final String[] SHAPE_NAMES = {"Whole", "Square", "4:3", "3:4", "16:9"};
    private static final float[] SHAPES = {0, 1, 4f / 3, 3f / 4, 16f / 9};

    private final Activity activity;
    private final Palette palette;
    private final PhotoDraft draft;
    private final Bitmap preview;
    private final Host host;
    private Dialog dialog;
    private AlertDialog question;
    private Sheet sheet;
    private TextView undo, done, status;
    private LinearLayout options;
    private ProgressBar spinner;
    private final List<View> controls = new ArrayList<>();
    private boolean busy, closed;

    /** {@code preview} is the upright picture, sampled for the screen; the editor recycles it. */
    PhotoEditor(Activity activity, Palette palette, PhotoDraft draft, Bitmap preview, Host host) {
        this.activity = activity;
        this.palette = palette;
        this.draft = draft;
        this.preview = preview;
        this.host = host;
    }

    private int dp(int value) { return ScreenParts.dp(activity, value); }

    void show() {
        dialog = FullScreen.dialog(activity, palette);
        Context context = dialog.getContext();
        boolean wide = activity.getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;

        LinearLayout root = new LinearLayout(context);
        root.setOrientation(wide ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        root.setBackgroundColor(palette.background);
        root.setFitsSystemWindows(true);

        LinearLayout stage = new LinearLayout(context);
        stage.setOrientation(LinearLayout.VERTICAL);
        LinearLayout header = new LinearLayout(context);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView close = button("✕", "Cancel editing", this::leave);
        header.addView(close);
        TextView title = ScreenParts.text(context, "Edit photo", 18, palette.ink);
        ScreenParts.heading(title);
        header.addView(title, new LinearLayout.LayoutParams(0, -2, 1));
        undo = button("Undo", null, () -> {
            if (draft.edit.undo()) changed("Undone");
        });
        header.addView(undo);
        done = button("Done", null, () -> {
            if (busy) return;
            draft.finish();
            rebuild();
            host.done();
        });
        done.setTextColor(palette.linkStrong);
        header.addView(done);
        stage.addView(header, new LinearLayout.LayoutParams(-1, -2));

        FrameLayout area = new FrameLayout(context);
        sheet = new Sheet(context);
        area.addView(sheet, new FrameLayout.LayoutParams(-1, -1));
        spinner = new ProgressBar(context);
        spinner.setContentDescription("Saving changes");
        spinner.setVisibility(View.GONE);
        area.addView(spinner, new FrameLayout.LayoutParams(-2, -2, Gravity.CENTER));
        stage.addView(area, new LinearLayout.LayoutParams(-1, 0, 1));

        // Never more than part of the screen, however large the text, so the picture stays in view.
        ScrollView panel = new ScrollView(context) {
            @Override protected void onMeasure(int width, int height) {
                if (!wide) height = MeasureSpec.makeMeasureSpec(MeasureSpec.getSize(height) / 2, MeasureSpec.AT_MOST);
                super.onMeasure(width, height);
            }
        };
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        status = ScreenParts.text(context, "", 14, palette.muted);
        status.setPadding(dp(16), dp(6), dp(16), dp(2));
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        column.addView(status, new LinearLayout.LayoutParams(-1, -2));
        options = new LinearLayout(context);
        options.setOrientation(LinearLayout.VERTICAL);
        column.addView(options, new LinearLayout.LayoutParams(-1, -2));
        panel.addView(column);

        if (wide) {
            root.addView(stage, new LinearLayout.LayoutParams(0, -1, 3));
            root.addView(panel, new LinearLayout.LayoutParams(0, -1, 2));
        } else {
            root.addView(stage, new LinearLayout.LayoutParams(-1, 0, 1));
            root.addView(panel, new LinearLayout.LayoutParams(-1, -2));
        }

        dialog.setContentView(root);
        dialog.setCancelable(false);
        dialog.setOnKeyListener((d, key, event) -> {
            if (key != KeyEvent.KEYCODE_BACK) return false;
            if (event.getAction() == KeyEvent.ACTION_UP) back();
            return true;
        });
        Window window = dialog.getWindow();
        if (window != null) {
            FullScreen.apply(window, palette);
            if (LockGate.on(activity)) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        }
        FullScreen.show(dialog);
        rebuild();
        if (draft.typing != null) askWords();
    }

    /** Takes the editor off the screen without telling the host. */
    void close() {
        if (closed) return;
        closed = true;
        if (question != null) question.dismiss();
        if (dialog != null) dialog.dismiss();
        preview.recycle();
    }

    /** While the photo is being saved nothing can be changed. */
    void busy(boolean on) {
        if (closed) return;
        busy = on;
        spinner.setVisibility(on ? View.VISIBLE : View.GONE);
        for (View control : controls) control.setEnabled(!on);
        if (on) {
            status.setText("Saving changes…");
            status.setVisibility(View.VISIBLE);
        } else rebuild();
    }

    void say(String text) {
        if (!closed) Toast.makeText(activity, text, Toast.LENGTH_LONG).show();
    }

    /** Back first leaves the tool, then the editor. */
    private void back() {
        if (busy) return;
        if (draft.frame != null || draft.placing != null) {
            draft.settle();
            draft.tool = PhotoDraft.NONE;
            rebuild();
        } else if (draft.tool != PhotoDraft.NONE) {
            draft.tool = PhotoDraft.NONE;
            rebuild();
        } else leave();
    }

    /** Leaving asks first when something would be lost. */
    private void leave() {
        if (busy || closed) return;
        if (!draft.unsaved()) {
            draft.settle();
            host.left();
            return;
        }
        ask(new AlertDialog.Builder(activity).setTitle("Discard your changes?")
                .setNegativeButton("Keep editing", null)
                .setPositiveButton("Discard", (d, which) -> {
                    draft.revert();
                    host.left();
                }).create());
    }

    private void ask(AlertDialog next) {
        if (question != null) question.dismiss();
        question = next;
        next.show();
    }

    // ---- the panel ------------------------------------------------------------------------------

    /** A button at least 48dp high and wide. */
    private TextView button(String label, String said, Runnable press) {
        Context context = dialog.getContext();
        TextView view = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setText(label);
        view.setTextSize(15);
        view.setTextColor(palette.link);
        view.setGravity(Gravity.CENTER);
        view.setPadding(dp(12), dp(8), dp(12), dp(8));
        view.setMinWidth(dp(48));
        view.setMinimumWidth(dp(48));
        view.setMinHeight(dp(48));
        view.setMinimumHeight(dp(48));
        view.setFocusable(true);
        if (said != null) view.setContentDescription(said);
        view.setOnClickListener(v -> {
            if (!busy && !closed) press.run();
        });
        controls.add(view);
        return view;
    }

    private void chosen(View view, boolean chosen) {
        view.setSelected(chosen);
        GradientDrawable ground = new GradientDrawable();
        ground.setCornerRadius(dp(18));
        ground.setColor(chosen ? palette.chip : 0);
        view.setBackground(ground);
    }

    /** A row that scrolls sideways when its buttons do not fit, as with large text. */
    private LinearLayout row() {
        Context context = dialog.getContext();
        HorizontalScrollView scroll = new HorizontalScrollView(context);
        LinearLayout row = new LinearLayout(context);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(4), 0, dp(4), 0);
        scroll.addView(row);
        options.addView(scroll, new LinearLayout.LayoutParams(-1, -2));
        return row;
    }

    private void changed(String said) {
        sheet.pending = null;
        rebuild();
        sheet.announceForAccessibility(said);
    }

    private void rebuild() {
        if (closed) return;
        while (controls.size() > 3) controls.remove(controls.size() - 1); // Close, Undo and Done stay.
        options.removeAllViews();
        boolean mode = draft.frame != null || draft.placing != null;
        undo.setEnabled(!busy && !mode && !draft.edit.steps().isEmpty());
        undo.setTextColor(!mode && !draft.edit.steps().isEmpty() ? palette.link : palette.muted);
        String hint = "";
        if (draft.frame != null) {
            cutting();
            hint = kept();
        } else if (draft.placing != null) {
            placing();
            hint = "Move the words with your finger or the arrows.";
        } else {
            if (draft.tool == PhotoDraft.DRAW) {
                colors(row());
                LinearLayout widths = row();
                for (int i = 0; i < PhotoEdit.WIDTHS.length; i++) {
                    int width = i;
                    TextView button = button(PhotoEdit.WIDTH_NAMES[i], PhotoEdit.WIDTH_NAMES[i] + " line", () -> {
                        draft.width = width;
                        rebuild();
                    });
                    chosen(button, draft.width == i);
                    widths.addView(button);
                }
                hint = "Draw on the photo with your finger.";
            }
            tools();
        }
        int[] size = draft.edit.scaled();
        if (size != null) hint = (hint.isEmpty() ? "" : hint + "\n") + "This photo is large. Once edited it is sent at "
                + size[0] + " × " + size[1] + ".";
        status.setText(hint);
        status.setVisibility(hint.isEmpty() ? View.GONE : View.VISIBLE);
        sheet.setContentDescription("Photo being edited, " + draft.edit.steps().size() + " changes");
        sheet.invalidate();
    }

    private void tools() {
        LinearLayout tools = row();
        TextView cut = button("Crop", null, () -> {
            draft.tool = PhotoDraft.CUT;
            draft.frame = PhotoEdit.frame();
            rebuild();
        });
        tools.addView(cut);
        tools.addView(button("Turn", "Turn a quarter to the right", () -> {
            if (draft.edit.turn()) changed("Turned");
        }));
        TextView draw = button("Draw", null, () -> {
            draft.tool = draft.tool == PhotoDraft.DRAW ? PhotoDraft.NONE : PhotoDraft.DRAW;
            rebuild();
        });
        chosen(draw, draft.tool == PhotoDraft.DRAW);
        tools.addView(draw);
        tools.addView(button("Text", "Add text", () -> {
            draft.tool = PhotoDraft.TEXT;
            draft.typing = "";
            rebuild();
            askWords();
        }));
    }

    private void colors(LinearLayout into) {
        for (int i = 0; i < PhotoEdit.COLORS.length; i++) {
            int color = i;
            TextView button = button("●", PhotoEdit.COLOR_NAMES[i], () -> {
                draft.color = color;
                rebuild();
            });
            button.setTextSize(26);
            button.setTextColor(PhotoEdit.COLORS[i]);
            button.setShadowLayer(3, 0, 0, palette.ink);
            chosen(button, draft.color == i);
            into.addView(button);
        }
    }

    private void cutting() {
        LinearLayout shapes = row();
        for (int i = 0; i < SHAPES.length; i++) {
            float shape = SHAPES[i];
            shapes.addView(button(SHAPE_NAMES[i], i == 0 ? "Keep the whole picture" : "Crop to " + SHAPE_NAMES[i], () -> {
                draft.frame = shape == 0 ? PhotoEdit.frame() : draft.edit.shaped(shape);
                framed();
            }));
        }
        // Left and right are the picture's own, so these rows do not mirror.
        LinearLayout edges = row();
        edges.setLayoutDirection(View.LAYOUT_DIRECTION_LTR);
        String[] names = {"Left", "Top", "Right", "Bottom"};
        for (int i = 0; i < names.length; i++) {
            int side = i;
            TextView button = button(names[i], names[i] + " edge", () -> {
                draft.side = side;
                rebuild();
            });
            chosen(button, draft.side == i);
            edges.addView(button);
        }
        LinearLayout moves = row();
        moves.addView(button("Move in", "Move the " + names[draft.side].toLowerCase() + " edge in", () -> {
            draft.frame = PhotoEdit.edge(draft.frame, draft.side, NUDGE);
            framed();
        }));
        moves.addView(button("Move out", "Move the " + names[draft.side].toLowerCase() + " edge out", () -> {
            draft.frame = PhotoEdit.edge(draft.frame, draft.side, -NUDGE);
            framed();
        }));
        LinearLayout ends = row();
        ends.addView(button("Apply crop", null, () -> {
            float[] frame = draft.frame;
            draft.frame = null;
            draft.tool = PhotoDraft.NONE;
            if (draft.edit.cut(frame[0], frame[1], frame[2], frame[3])) changed("Cropped");
            else rebuild();
        }));
        ends.addView(button("Reset crop", "Show the whole photo again", () -> {
            draft.frame = PhotoEdit.frame();
            if (draft.edit.uncut()) changed("The whole photo is back");
            else rebuild();
        }));
        ends.addView(button("Cancel", "Cancel crop", () -> {
            draft.frame = null;
            draft.tool = PhotoDraft.NONE;
            rebuild();
        }));
    }

    private void framed() {
        rebuild();
        sheet.announceForAccessibility(kept());
    }

    private String kept() {
        float[] frame = draft.frame;
        return "Keeps " + Math.round((frame[2] - frame[0]) * 100) + "% of the width and "
                + Math.round((frame[3] - frame[1]) * 100) + "% of the height.";
    }

    private void placing() {
        LinearLayout arrows = row();
        arrows.setLayoutDirection(View.LAYOUT_DIRECTION_LTR);
        String[] marks = {"←", "→", "↑", "↓"}, said = {"Move words left", "Move words right", "Move words up",
                "Move words down"};
        for (int i = 0; i < marks.length; i++) {
            float x = i == 0 ? -NUDGE : i == 1 ? NUDGE : 0, y = i == 2 ? -NUDGE : i == 3 ? NUDGE : 0;
            TextView button = button(marks[i], said[i], () -> {
                draft.placeX = PhotoEdit.clamp(draft.placeX + x);
                draft.placeY = PhotoEdit.clamp(draft.placeY + y);
                sheet.invalidate();
                sheet.announceForAccessibility("Words " + Math.round(draft.placeX * 100) + "% across, "
                        + Math.round(draft.placeY * 100) + "% down");
            });
            button.setTextSize(20);
            arrows.addView(button);
        }
        colors(row());
        LinearLayout sizes = row();
        for (int i = 0; i < PhotoEdit.SIZES.length; i++) {
            int size = i;
            TextView button = button(PhotoEdit.SIZE_NAMES[i], PhotoEdit.SIZE_NAMES[i] + " text", () -> {
                draft.size = size;
                rebuild();
            });
            chosen(button, draft.size == i);
            sizes.addView(button);
        }
        LinearLayout ends = row();
        ends.addView(button("Place", "Place the words", () -> {
            draft.finish();
            draft.tool = PhotoDraft.NONE;
            changed("Words placed");
        }));
        ends.addView(button("Change words", null, () -> {
            draft.typing = draft.placing;
            askWords();
        }));
        ends.addView(button("Cancel", "Cancel text", () -> {
            draft.settle();
            draft.tool = PhotoDraft.NONE;
            rebuild();
        }));
    }

    private void askWords() {
        EditText input = new EditText(activity);
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        input.setFilters(new InputFilter[] {new InputFilter.LengthFilter(PhotoEdit.MAX_WORDS)});
        input.setHint("Words");
        input.setMaxLines(PhotoEdit.MAX_LINES);
        input.setSaveEnabled(false);
        input.setText(draft.typing);
        input.setSelection(input.length());
        // Kept as it is typed, so that a turn of the phone loses nothing.
        input.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence text, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence text, int start, int before, int count) {}
            @Override public void afterTextChanged(Editable text) {
                if (!closed && draft.typing != null) draft.typing = text.toString();
            }
        });
        AlertDialog words = new AlertDialog.Builder(activity).setTitle("Text on photo").setView(input)
                .setNegativeButton("Cancel", (d, which) -> {
                    draft.typing = null;
                    if (draft.placing == null) draft.tool = PhotoDraft.NONE;
                    rebuild();
                })
                .setPositiveButton("OK", (d, which) -> {
                    String typed = PhotoEdit.words(input.getText().toString());
                    draft.typing = null;
                    draft.placing = typed.isEmpty() ? null : typed;
                    if (draft.placing == null) draft.tool = PhotoDraft.NONE;
                    rebuild();
                }).create();
        words.setOnCancelListener(d -> {
            draft.typing = null;
            if (draft.placing == null) draft.tool = PhotoDraft.NONE;
            rebuild();
        });
        ask(words);
        Window window = words.getWindow();
        if (window != null) {
            if (LockGate.on(activity)) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
        }
        input.requestFocus();
    }

    // ---- the picture ----------------------------------------------------------------------------

    /** The picture as it is now, with the frame of a cut over it while one is set. It never mirrors. */
    private final class Sheet extends View {
        /** A line being drawn. */
        PhotoEdit.Step pending;
        private final RectF shown = new RectF();
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private float[] line = new float[256];
        private int count;
        /** What a finger holds of the frame: edges as bits, or all four to move it. */
        private int held;
        private float lastX, lastY;

        Sheet(Context context) { super(context); }

        /** Where the picture stands in the view. */
        private void place() {
            float margin = dp(16), wide = Math.max(1, getWidth() - 2 * margin), high = Math.max(1, getHeight() - 2 * margin);
            float aspect = draft.edit.aspect();
            float w = Math.min(wide, high * aspect), h = w / aspect;
            shown.set((getWidth() - w) / 2, (getHeight() - h) / 2, (getWidth() + w) / 2, (getHeight() + h) / 2);
        }

        @Override protected void onDraw(Canvas canvas) {
            if (closed) return;
            place();
            PhotoEdit edit = draft.edit;
            PhotoEdit.Step over = draft.placing == null ? pending : edit.placed(draft.placing, draft.placeX,
                    draft.placeY, PhotoEdit.COLORS[draft.color], PhotoEdit.SIZES[draft.size]);
            int width = preview.getWidth(), height = preview.getHeight();
            float[] seen = PhotoEdit.concat(new float[] {1, 0, shown.left, 0, 1, shown.top, 0, 0, 1},
                    edit.matrix(width, height, shown.width(), shown.height()));
            canvas.save();
            canvas.clipRect(shown);
            PhotoRender.paint(canvas, preview, new float[] {1, 0, 0, 0, 1, 0, 0, 0, 1}, width, height, seen,
                    edit.steps(), over);
            canvas.restore();
            if (draft.frame != null) frame(canvas);
        }

        private void frame(Canvas canvas) {
            float[] frame = draft.frame;
            float left = shown.left + frame[0] * shown.width(), top = shown.top + frame[1] * shown.height();
            float right = shown.left + frame[2] * shown.width(), bottom = shown.top + frame[3] * shown.height();
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(0x99000000);
            canvas.drawRect(shown.left, shown.top, shown.right, top, paint);
            canvas.drawRect(shown.left, bottom, shown.right, shown.bottom, paint);
            canvas.drawRect(shown.left, top, left, bottom, paint);
            canvas.drawRect(right, top, shown.right, bottom, paint);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(dp(2));
            paint.setColor(0xffffffff);
            canvas.drawRect(left, top, right, bottom, paint);
            paint.setStyle(Paint.Style.FILL);
            for (float x : new float[] {left, right})
                for (float y : new float[] {top, bottom}) canvas.drawCircle(x, y, dp(8), paint);
        }

        @Override public boolean onTouchEvent(MotionEvent event) {
            if (busy || closed) return true;
            place();
            float u = (event.getX() - shown.left) / shown.width(), v = (event.getY() - shown.top) / shown.height();
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) getParent().requestDisallowInterceptTouchEvent(true);
            if (draft.frame != null) drag(action, u, v);
            else if (draft.placing != null) {
                if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE) {
                    draft.placeX = PhotoEdit.clamp(u);
                    draft.placeY = PhotoEdit.clamp(v);
                    invalidate();
                }
            } else if (draft.tool == PhotoDraft.DRAW) draw(action, u, v);
            return true;
        }

        private void draw(int action, float u, float v) {
            float width = PhotoEdit.WIDTHS[draft.width];
            int color = PhotoEdit.COLORS[draft.color];
            if (action == MotionEvent.ACTION_DOWN) {
                count = 0;
                if (u < 0 || u > 1 || v < 0 || v > 1) return;
            } else if (count == 0) return;
            if (action == MotionEvent.ACTION_CANCEL || action == MotionEvent.ACTION_POINTER_DOWN) {
                count = 0;
                pending = null;
            } else if (action == MotionEvent.ACTION_UP) {
                add(u, v);
                if (!draft.edit.stroke(line, count, color, width)) say("This photo has as many changes as it can take.");
                count = 0;
                pending = null;
                rebuild();
            } else {
                add(u, v);
                pending = draft.edit.line(line, count, color, width);
            }
            invalidate();
        }

        private void add(float u, float v) {
            // Points closer than the eye can tell apart are left out, which also bounds a long line.
            if (count >= 2 && Math.abs(u - line[count - 2]) < 0.002f && Math.abs(v - line[count - 1]) < 0.002f) return;
            if (count >= 2 * PhotoEdit.MAX_POINTS) return;
            if (count == line.length) line = java.util.Arrays.copyOf(line, line.length * 2);
            line[count++] = u;
            line[count++] = v;
        }

        private void drag(int action, float u, float v) {
            float[] frame = draft.frame;
            if (action == MotionEvent.ACTION_DOWN) {
                float reachX = dp(32) / shown.width(), reachY = dp(32) / shown.height();
                held = 0;
                if (Math.abs(u - frame[0]) < reachX) held |= 1 << PhotoEdit.LEFT;
                else if (Math.abs(u - frame[2]) < reachX) held |= 1 << PhotoEdit.RIGHT;
                if (Math.abs(v - frame[1]) < reachY) held |= 1 << PhotoEdit.TOP;
                else if (Math.abs(v - frame[3]) < reachY) held |= 1 << PhotoEdit.BOTTOM;
                if (held == 0 && u > frame[0] && u < frame[2] && v > frame[1] && v < frame[3]) held = 15;
                lastX = u;
                lastY = v;
            } else if (action == MotionEvent.ACTION_MOVE && held != 0) {
                if (held == 15) {
                    float dx = Math.max(-frame[0], Math.min(u - lastX, 1 - frame[2]));
                    float dy = Math.max(-frame[1], Math.min(v - lastY, 1 - frame[3]));
                    draft.frame = new float[] {frame[0] + dx, frame[1] + dy, frame[2] + dx, frame[3] + dy};
                } else {
                    for (int side = 0; side < 4; side++) {
                        if ((held & 1 << side) == 0) continue;
                        float at = draft.frame[side], to = side % 2 == 0 ? u : v;
                        draft.frame = PhotoEdit.edge(draft.frame, side, side < 2 ? to - at : at - to);
                    }
                }
                lastX = u;
                lastY = v;
                invalidate();
            } else if (action == MotionEvent.ACTION_UP) {
                rebuild();
            }
        }
    }
}
