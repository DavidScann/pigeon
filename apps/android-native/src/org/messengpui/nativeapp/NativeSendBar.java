package org.messengpui.nativeapp;

import android.content.Context;
import android.content.res.Configuration;
import android.graphics.Typeface;
import android.net.Uri;
import android.graphics.drawable.GradientDrawable;
import android.os.SystemClock;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityManager;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.function.Consumer;
import org.messengpui.nativeapp.ChatDrafts.Draft;

/**
 * The text box and Send button for a supported chat, with the line that says how the
 * newest send ended. Its behaviour lives in {@link NativeSendFlow}.
 *
 * <p>There is no retry control. The button is disabled from the press until the session reports how
 * the request ended, and an outcome that is not known is shown as such, never as a prompt to try again.
 */
final class NativeSendBar {
    /** The header line of an encrypted chat that is open for sending; an unencrypted one has none. */
    static final String ENCRYPTED_NOTICE = "End-to-end encrypted";
    /** Shown on the send button while the box is empty; pressing it sends this text. An implementation choice: Messenger's own like may be a sticker. */
    static final String LIKE = "\uD83D\uDC4D";
    /** The record dot. A text glyph, not an emoji, so it stays visible in dark mode. */
    static final String RECORD = "\u25CF";
    static final String DISCARD = "\u00D7";
    private static final String ATTACH = "Attach a photo, sticker, GIF, video or file";

    private final Context context;
    private final float density;
    private final NativeInboxView.Features features;
    private final NativeSendFlow flow;
    private final LinearLayout root;
    private final EditText input;
    /** Where the one character just typed ends, or -1. */
    private int typed = -1;
    /** The text once the sign after a new emoji is deleted, and then what the emoji between these two places was typed as. */
    private String afterDelete, given;
    private int givenAt, givenEnd;
    /** What TalkBack calls the box. The visible hint is the same short word for every chat. */
    private String inputLabel;
    /** Whether the box is empty and so keeps its hint on one line. */
    private boolean oneLine;
    private final TextView send, line;
    private final LinearLayout parent;
    /** Stands where the composer would, for a chat whose folder forbids replies. Made when first needed. */
    private TextView held;
    /** Holds the choices under the held line for a request, spam or blocked chat, and names what they were built for. */
    private LinearLayout heldChoices;
    private String heldChoicesFor;
    /** The line above the composer of a restricted person\u2019s chat, and the chat it was read for. */
    private final LinearLayout restricted;
    private String restrictedFor;
    private Consumer<String> heldChanged;
    private TextView attach, camera, gallery, emojis, mic;
    /** The row of the box and its buttons, and what stands over it while a voice message is made. */
    private LinearLayout entry;
    private RecordBar record;
    /** The line shown while the microphone is held. */
    private TextView holdHint;
    private HoldToRecord hold;
    private Runnable holdTimer, hideHint;
    /** The quick reaction held on Send, and what it was when the finger went down. */
    private HoldToSize sizing;
    private final HeldEmoji heldEmoji = new HeldEmoji();
    private ViewGroup messages;
    private Runnable sizeTimer;
    private String sizedEmoji;
    private long sizedIn;
    /** The composer generation the microphone was pressed in, and where on the screen. */
    private long pressedIn;
    private float pressedX, pressedY;
    /** The emoji and sticker panel in the keyboard's place; null where the host offers none. */
    private final ComposerPanel panel;
    private final ComposerFold fold = new ComposerFold();
    /** True while a voice note is being recorded; the host drives this through {@link #voiceState}. */
    private boolean recording, replacing, turning, choosing;
    private final Palette palette;
    private int accent;
    /** The open chat's theme, or null; and the grounds that change with it. */
    private ThemeLook look;
    private final GradientDrawable field = new GradientDrawable();
    private String quickEmoji = LIKE;
    private final Runnable changed;
    private final ChatDrafts drafts;
    private ChatDrafts.Slot slot;
    private NativeSendFlow.Kind draftKind;
    private boolean online;
    private String thread;
    private boolean loaded, dirty, mayHaveSaved;
    private String draftNotice = "";
    private long writeVersion;
    private final Runnable saveLater = this::flushDraft;
    private final Runnable expireRows;
    /** The id of the message being edited, or null. While set, Send becomes "Save edit" and routes to submitEdit. */
    private String editTarget, previousDraft;
    private NativeInboxCompose.Reply quote;
    /** What the replies on their way answer, by message, for one whose text comes back to the box. */
    private final java.util.Map<String, NativeInboxCompose.Reply> submittedQuotes = new java.util.HashMap<>();
    /** A second tap this soon after a send is the same tap. */
    private static final long DOUBLE_TAP_MS = 500;
    private long quietUntil;
    /** Whom a reply answers: "yourself", a name, or null when it is not known. */
    private java.util.function.Function<NativeInboxCompose.Reply, String> author = reply -> reply.name;
    /** Told when a new message has been handed to the session. */
    private Runnable sent;
    private final LinearLayout contextRow;
    private final TextView contextText, cancelContext;
    /** What is answered where that is a picture, beside the line that says so. */
    private QuotedTile contextPicture;
    /** The card of a link in the box, or null without a host. */
    private final LinkDraftRow linkRow;
    /** Names inserted into the box. Kept aside while an edit borrows it. */
    private List<Mentions.Span> mentions = new ArrayList<>(), previousMentions;
    private String beforeChange;
    /** Who the open "@" can name, and which "@" that list was read for. */
    private final LinearLayout suggestions;
    private List<Mentions.Member> members = new ArrayList<>();
    private String membersFor;
    /** True while a chosen name is being put in, so it is not offered again. */
    private boolean inserting;
    /** True while the box carries mention styling that may need removing. */
    private boolean styled;

    /** Files that wait above the box and go with its text. */
    interface Carried {
        android.view.View view();
        /** The chat whose files stand there, or null for none. */
        void shows(String thread);
        boolean any();
        /** Sends them all: null when refused, else the words that none of them could carry. */
        String send(String words);
        void onChanged(Runnable listener);
        void wear(int ground, int ink, int quiet);
    }

    private Carried carried;
    private final LinearLayout status;

    void carry(Carried files) {
        carried = files;
        status.addView(files.view());
        if (look != null) files.wear(look.field, look.fieldInk, look.fieldHint);
        files.onChanged(this::render);
        render();
    }

    private boolean carrying() { return carried != null && !editing() && carried.any(); }

    /** What stands in the box, for a screen over it that also takes the words. */
    String words() { return editing() ? "" : input.getText().toString(); }

    void words(String text) {
        if (!ready() || editing() || text.equals(words())) return;
        replaceInput(text);
        input.setSelection(text.length());
        changedDraft();
        sendLabel();
    }

    void sendNow() { press(); }

    NativeSendBar(Context context, LinearLayout parent, float density, NativeSendFlow.Sender sender, Runnable changed) {
        this(context, parent, density, sender, changed, null);
    }

    NativeSendBar(Context context, LinearLayout parent, float density, NativeSendFlow.Sender sender, Runnable changed,
            NativeInboxView.Features features) {
        this.context = context;
        this.features = features;
        this.parent = parent;
        this.drafts = features == null ? new ChatDrafts.Memory() : features.drafts();
        this.palette = features == null ? Palette.LIGHT : features.palette();
        this.accent = palette.link;
        this.density = density;
        this.changed = changed;
        flow = new NativeSendFlow(sender, this::render);
        // Armed again afterwards: a timer may run a moment before the wait is over.
        expireRows = () -> { flow.expire(); armExpiry(); };
        root = new LinearLayout(context);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setVisibility(View.GONE);
        line = new TextView(context);
        line.setTextSize(14);
        line.setTextColor(palette.muted);
        line.setTypeface(Typeface.create("sans-serif", Typeface.NORMAL));
        line.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        line.setPadding(dp(16), dp(4), dp(16), 0);
        contextRow = new LinearLayout(context);
        contextRow.setGravity(Gravity.CENTER_VERTICAL);
        contextRow.setPadding(dp(16), dp(4), dp(4), dp(4));
        contextRow.setBackgroundColor(palette.surface);
        contextText = new TextView(context);
        contextText.setTextSize(14);
        contextText.setTextColor(palette.ink);
        contextText.setMaxLines(2);
        contextText.setEllipsize(android.text.TextUtils.TruncateAt.END);
        contextText.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        contextRow.addView(contextText, new LinearLayout.LayoutParams(0, -2, 1));
        cancelContext = tool(DISCARD, "Cancel reply");
        cancelContext.setOnClickListener(v -> cancelMode());
        contextRow.addView(cancelContext, touch(cancelContext, 48));
        contextRow.setVisibility(View.GONE);
        linkRow = features == null ? null : new LinkDraftRow(context, density, palette, features, tool(DISCARD, "Remove preview"));
        suggestions = new LinearLayout(context);
        suggestions.setOrientation(LinearLayout.VERTICAL);
        suggestions.setBackgroundColor(palette.surface);
        suggestions.setVisibility(View.GONE);
        status = new LinearLayout(context);
        status.setOrientation(LinearLayout.VERTICAL);
        status.addView(line);
        status.addView(contextRow);
        status.addView(suggestions);
        holdHint = new TextView(context);
        holdHint.setTextSize(14);
        holdHint.setTextColor(palette.muted);
        holdHint.setPadding(dp(16), dp(4), dp(16), 0);
        holdHint.setVisibility(View.GONE);
        status.addView(holdHint);
        restricted = new LinearLayout(context);
        restricted.setOrientation(LinearLayout.VERTICAL);
        status.addView(restricted);
        if (linkRow != null) status.addView(linkRow);
        root.addView(status);
        LinearLayout bar = entry = new LinearLayout(context);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(4), dp(8), dp(4), dp(8));
        input = new EditText(context) {
            @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(info);
                if (inputLabel == null) return;
                info.setHintText(inputLabel);
                if (length() == 0) info.setText(inputLabel);
            }
            @Override public InputConnection onCreateInputConnection(EditorInfo info) {
                InputConnection own = super.onCreateInputConnection(info);
                return features == null ? own : PictureInput.connection(own, info, 
                        (pictures, release) -> takeFiles(pictures, true, release));
            }
            @Override public boolean onTextContextMenuItem(int item) {
                if (item == android.R.id.paste && features != null) {
                    PictureInput.Pasted files = PictureInput.pasted(getContext());
                    if (files != null) {
                        // Consumed even when refused: the address of a file is not something to type.
                        takeFiles(files.files, files.pictures, () -> { });
                        return true;
                    }
                }
                return super.onTextContextMenuItem(item);
            }
        };
        input.setSaveEnabled(false);
        input.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        input.setImeOptions(EditorInfo.IME_ACTION_NONE
                | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        input.setMaxLines(4);
        input.setMinHeight(dp(48));
        input.setTextSize(16);
        input.setTextColor(palette.ink);
        input.setHintTextColor(palette.muted);
        field.setColor(palette.surface);
        field.setCornerRadius(dp(24));
        input.setBackground(field);
        input.setPadding(dp(16), dp(12), dp(16), dp(12));
        input.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {
                beforeChange = replacing || mentions.isEmpty() ? null : s.toString();
            }
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                if (beforeChange != null) mentions = Mentions.edited(mentions, beforeChange, s, start, before, count);
                beforeChange = null;
                typed = !replacing && !turning && count == before + 1 ? start + count : -1;
            }
            @Override public void afterTextChanged(Editable s) {
                // The change it makes comes here again.
                if (!replacing && turned()) return;
                if (!replacing) {
                    restyle();
                    if (!inserting) suggest();
                }
                fold.typed();
                linkChanged();
                sendLabel();
                keepHintOnOneLine();
                if (!replacing && !editing() && loaded) {
                    changedDraft();
                    flow.inputChanged(s.length() > 0, System.nanoTime() / 1_000_000L);
                }
            }
        });
        if (features != null) {
            attach = tool("＋", ATTACH);
            attach.setOnClickListener(v -> attachPressed());
            bar.addView(attach, touch(attach, 48));
            camera = tool("", "Open camera");
            camera.setOnClickListener(v -> take(false));
            bar.addView(camera, touch(camera, 48));
            gallery = tool("", "Open photo gallery");
            gallery.setOnClickListener(v -> take(true));
            bar.addView(gallery, touch(gallery, 48));
            // Only for an enabled chat, and only while the box is empty or a recording is in flight.
            mic = tool(RECORD, "Record voice message");
            mic.setVisibility(View.GONE);
            mic.setOnClickListener(v -> { if (features != null && ready() && flow.canWrite()) features.voice(thread, NativeSendBar.this); });
            holdable(mic);
            bar.addView(mic, touch(mic, 48));
        }
        LinearLayout.LayoutParams box = new LinearLayout.LayoutParams(0, -2, 1);
        box.setMarginStart(dp(12));
        bar.addView(input, box);
        if (features != null) {
            // The emoji key lies over the end of the box, whose text stops before it.
            emojis = tool("☺", "Insert emoji");
            emojis.setOnClickListener(v -> emojiPressed());
            LinearLayout.LayoutParams inside = touch(emojis, 48);
            inside.setMarginStart(-dp(48));
            bar.addView(emojis, inside);
            input.setPaddingRelative(dp(16), dp(12), dp(48), dp(12));
        }
        send = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        send.setText("Send");
        send.setTextSize(16);
        send.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        send.setGravity(Gravity.CENTER);
        send.setPadding(dp(12), dp(12), dp(12), dp(12));
        send.setMinWidth(dp(48));
        send.setMinHeight(dp(48));
        send.setFocusable(true);
        send.setOnClickListener(view -> press());
        sizable(send);
        bar.addView(send, new LinearLayout.LayoutParams(-2, -2));
        // What the record bar throws away or sends moves past its row.
        bar.setClipChildren(false);
        bar.setClipToPadding(false);
        root.setClipChildren(false);
        root.addView(bar);
        ComposerPanel.Host host = features == null ? null : features.panelHost();
        panel = host == null ? null : new ComposerPanel(context, host, palette, density, panelKeys());
        if (panel != null) {
            root.addView(panel, new LinearLayout.LayoutParams(-1, -2));
            host.watch(root, panel::keyboardMoved);
            input.setOnClickListener(v -> { if (panel.open()) panel.toKeyboard(); });
        }
        if (features != null) {
            record = new RecordBar(context, palette, density, entry, new RecordBar.Control() {
                @Override public void discard() { features.voiceDiscard(); }
                @Override public void stop() { features.voiceStop(); }
                @Override public void play() { features.voicePlay(); }
                @Override public void send() { features.voiceSend(); }
            });
            root.addView(record, new LinearLayout.LayoutParams(-1, dp(64)));
        }
        parent.addView(root, new LinearLayout.LayoutParams(-1, -2));
        keepHintOnOneLine();
    }

    /**
     * Press and hold on the microphone, beside its tap. Under touch exploration only the tap way is left, as a
     * held touch there belongs to the screen reader.
     */
    private void holdable(TextView button) {
        hold = new HoldToRecord(new HoldToRecord.Recorder() {
            @Override public boolean start() {
                if (!ready() || !flow.canWrite() || flow.generation() != pressedIn) return false;
                if (!features.voiceHold(thread, NativeSendBar.this)) return false;
                button.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
                return true;
            }
            @Override public void lock() {
                holdHint.setVisibility(View.GONE);
                button.setPressed(false);
                button.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
                hideSoftInput();
                record.locked(pressedX);
            }
            @Override public void finish() {
                holdHint.setVisibility(View.GONE);
                record.ends(RecordBar.SENT);
                features.voiceSend();
            }
            @Override public void discard(boolean tooShort) {
                record.ends(RecordBar.DELETED);
                features.voiceDiscard();
                if (tooShort) flash("Hold longer to record, or tap");
                // Seen falling into the bin, so only said.
                else root.announceForAccessibility("Recording deleted");
            }
        }, dp(96), dp(72));
        holdTimer = () -> { hold.held(System.nanoTime() / 1_000_000L); showHold(); };
        hideHint = () -> { if (!hold.holding()) holdHint.setVisibility(View.GONE); };
        boolean[] ours = {false};
        button.setOnTouchListener((view, event) -> {
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                ours[0] = !recording && !exploring();
                if (!ours[0]) return false;
                pressedIn = flow.generation();
                hold.down(along(view, event), event.getRawY());
                pressedX = event.getRawX();
                pressedY = event.getRawY();
                view.setPressed(true);
                // Nothing above may take the finger away to scroll while it is held.
                if (view.getParent() != null) view.getParent().requestDisallowInterceptTouchEvent(true);
                view.postDelayed(holdTimer, ViewConfiguration.getLongPressTimeout());
                return true;
            }
            if (!ours[0]) return false;
            if (action == MotionEvent.ACTION_MOVE) hold.move(along(view, event), event.getRawY());
            else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                view.removeCallbacks(holdTimer);
                view.setPressed(false);
                if (action == MotionEvent.ACTION_CANCEL) hold.cancel();
                else if (hold.up(System.nanoTime() / 1_000_000L)) view.performClick();
            }
            showHold();
            return true;
        });
    }

    /** The list above, where a held emoji grows. */
    void over(ViewGroup rows) { messages = rows; }

    /** A message of one's own is about to be drawn at the foot of the list. */
    void landed() { heldEmoji.landed(); }

    /** Where the finger is along the line of writing. */
    private static float along(View view, MotionEvent event) {
        return view.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL ? -event.getRawX() : event.getRawX();
    }

    /**
     * Press and hold on the quick reaction, beside its tap, to send it larger. Only in a plain chat with an
     * empty box; anywhere else, and under touch exploration, the button has its tap alone.
     */
    private void sizable(TextView button) {
        sizing = new HoldToSize(new HoldToSize.Holder() {
            @Override public boolean begin() {
                if (!sizes() || flow.generation() != sizedIn || messages == null) return false;
                button.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
                heldEmoji.begin(button, messages);
                return true;
            }
            @Override public void send(int size) {
                heldEmoji.sent(size);
                press(size);
            }
            @Override public void drop() { heldEmoji.drop(); }
            @Override public void pop() {
                button.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
                button.setPressed(false);
                heldEmoji.pop();
            }
        }, dp(48));
        sizeTimer = new Runnable() {
            @Override public void run() {
                long now = SystemClock.uptimeMillis();
                sizing.rest(now);
                long grown = sizing.grow(now);
                if (grown < 0) return;
                heldEmoji.grow(grown);
                button.postOnAnimation(this);
            }
        };
        boolean[] ours = {false};
        button.setOnTouchListener((view, event) -> {
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                ours[0] = sizes() && !exploring();
                if (!ours[0]) return false;
                sizedIn = flow.generation();
                sizedEmoji = quickEmoji;
                sizing.down(event.getRawX(), event.getRawY());
                view.setPressed(true);
                if (view.getParent() != null) view.getParent().requestDisallowInterceptTouchEvent(true);
                view.postDelayed(sizeTimer, ViewConfiguration.getLongPressTimeout());
                return true;
            }
            if (!ours[0]) return false;
            if (action == MotionEvent.ACTION_MOVE) sizing.move(event.getRawX(), event.getRawY());
            else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                view.removeCallbacks(sizeTimer);
                view.setPressed(false);
                if (action == MotionEvent.ACTION_CANCEL) sizing.cancel();
                else if (sizing.up()) view.performClick();
            }
            if (sizing.holding()) heldEmoji.leaving(sizing.leaving());
            return true;
        });
    }

    /** Whether Send is now the quick reaction of a plain chat that can take it. */
    private boolean sizes() {
        return ready() && flow.kind() == NativeSendFlow.Kind.PLAIN && flow.canWrite() && !recording && !choosing
                && !editing() && !carrying() && quote == null && input.getText().length() == 0;
    }

    private void dropSizing() {
        if (sizing == null) return;
        send.removeCallbacks(sizeTimer);
        send.setPressed(false);
        sizing.cancel();
    }

    private boolean exploring() {
        AccessibilityManager reader = (AccessibilityManager) context.getSystemService(Context.ACCESSIBILITY_SERVICE);
        return reader != null && reader.isTouchExplorationEnabled();
    }

    private void showHold() {
        if (!hold.holding()) return;
        record.slid(hold.sideways(), hold.upwards(), hold.leaving());
    }

    /** Says for a moment why nothing was kept. */
    private void flash(String words) {
        holdHint.setText(words);
        holdHint.setVisibility(View.VISIBLE);
        holdHint.postDelayed(hideHint, 2500);
    }

    /** Ends a press that must not outlive its chat or the screen. */
    private void dropHold() {
        dropSizing();
        if (mic == null) return;
        mic.removeCallbacks(holdTimer);
        mic.setPressed(false);
        hold.cancel();
        holdHint.setVisibility(View.GONE);
    }

    /** A picture from the keyboard or the clipboard, for the chat that is open now. */
    private boolean takeFiles(List<Uri> files, boolean pictures, Runnable release) {
        return features.pasted(thread, this, files, pictures, release);
    }

    private ComposerPanel.Keys panelKeys() {
        return new ComposerPanel.Keys() {
            @Override public void insert(String emoji) { if (ready()) put(emoji); }
            @Override public void delete() {
                if (!ready()) return;
                input.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL));
                input.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DEL));
            }
            @Override public void search() { pickEmoji(true); }
            @Override public void changed() {
                arrange();
                styleComposer();
                refreshPanel();
            }
        };
    }

    /** While the buttons are folded away, the attach button is the arrow that brings them back. */
    private void attachPressed() {
        if (folded()) {
            fold.reopen();
            arrange();
            styleComposer();
        } else if (acceptsFile(thread, generation())) {
            closePanel();
            // Gone before the sheet is up, so that it cannot arrive under a panel the sheet then opens.
            hideSoftInput();
            features.pick(thread, this);
        }
    }

    private void take(boolean fromGallery) {
        if (!acceptsFile(thread, generation())) return;
        closePanel();
        hideSoftInput();
        features.take(thread, this, fromGallery);
    }

    /** Whether the box keeps room for its hint beside every key. */
    private boolean roomy() {
        Configuration screen = context.getResources().getConfiguration();
        return screen.screenWidthDp / Math.max(1f, screen.fontScale) >= 380;
    }

    private void emojiPressed() {
        if (!ready()) return;
        if (panel == null) pickEmoji(false);
        else keyboard(panel.key());
    }

    /** The searchable pop-up. A late answer is dropped unless the same box is still being written. */
    private void pickEmoji(boolean typing) {
        if (!ready()) return;
        long opened = generation();
        String editing = editTarget;
        java.util.function.Consumer<String> chosen = emoji -> {
            if (!ready() || opened != generation() || !Objects.equals(editing, editTarget)) return;
            put(emoji);
        };
        if (typing) features.search(thread, this, opened, chosen);
        else features.pickEmoji(chosen);
    }

    /** One emoji over the selection, or at the cursor. */
    private void put(String emoji) {
        if (emoji == null || EmojiText.count(emoji) != 1) return;
        int a = input.getSelectionStart(), b = input.getSelectionEnd();
        if (a < 0 || b < 0) a = b = input.getText().length();
        input.getText().replace(Math.min(a, b), Math.max(a, b), emoji);
        input.setSelection(Math.min(a, b) + emoji.length());
    }

    private boolean panelOpen() { return panel != null && panel.open(); }

    private boolean folded() {
        return attach != null && fold.folded(input.getText().length() > 0, recording, panelOpen());
    }

    /** Which of the buttons left of the box are on show, and what they and the emoji key are called. */
    private void arrange() {
        if (attach == null) return;
        boolean folded = folded(), mode = editing();
        attach.setVisibility(flow.visible() && !mode ? View.VISIBLE : View.GONE);
        // Only where a file could be sent now.
        boolean direct = flow.visible() && ready() && flow.canWrite() && !mode && !recording && !panelOpen()
                && !folded && roomy();
        for (TextView key : new TextView[]{camera, gallery}) key.setVisibility(direct ? View.VISIBLE : View.GONE);
        attach.setContentDescription(folded ? "More options" : ATTACH);
        boolean enabled = folded || ready() && flow.canWrite();
        attach.setEnabled(enabled);
        attach.setTextColor(enabled ? accent : quiet());
        emojis.setContentDescription(panelOpen() ? "Show keyboard" : "Insert emoji");
        // With no key before it the box keeps the screen's side margin itself.
        boolean first = true;
        for (TextView key : new TextView[]{attach, camera, gallery, mic}) first &= key.getVisibility() == View.GONE;
        LinearLayout.LayoutParams box = (LinearLayout.LayoutParams) input.getLayoutParams();
        int start = first ? dp(12) : 0;
        if (box.getMarginStart() == start) return;
        box.setMarginStart(start);
        input.setLayoutParams(box);
    }

    /** Keeps the sticker or GIF tab on the chat and composer generation that is open now. */
    private void refreshPanel() {
        if (panel == null || !panel.open()) return;
        String what = panel.tab() == ComposerPanelState.Tab.GIFS ? "GIFs" : "Stickers";
        String refusal = editing() || recording ? what + " can’t be sent while editing or recording."
                : offersStickers(thread, generation()) ? null : what + " can’t be sent right now.";
        panel.media(thread, this, generation(), refusal);
    }

    /** Back closes the panel before it leaves the chat. Returns whether there was one. */
    boolean closePanel() { return panel != null && panel.close(); }

    /** The attachment sheet's Stickers: the panel, on its second tab. */
    void showStickers() {
        if (panel != null && acceptsFile(thread, generation())) keyboard(panel.show(ComposerPanelState.Tab.STICKERS));
    }

    private void keyboard(ComposerPanelState.Keys wanted) {
        if (wanted == ComposerPanelState.Keys.HIDE) {
            hideSoftInput();
            // The cursor stays in the box, where the emoji will go.
            input.requestFocus();
        } else if (wanted == ComposerPanelState.Keys.SHOW) showKeyboard();
    }

    /** A multi-line box wraps its hint too, so it does not wrap while the box is empty. */
    private void keepHintOnOneLine() {
        boolean empty = input.length() == 0;
        if (empty == oneLine) return;
        oneLine = empty;
        input.setHorizontallyScrolling(empty);
    }

    /** At least this wide and 48dp high, and larger when the text in it is. */
    private LinearLayout.LayoutParams touch(TextView button, int width) {
        button.setMinWidth(dp(width));
        button.setMinHeight(dp(48));
        return new LinearLayout.LayoutParams(-2, -2);
    }

    private TextView tool(String symbol, String description) {
        TextView button = new TextView(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        button.setText(symbol);
        button.setTextSize(26);
        button.setGravity(Gravity.CENTER);
        button.setTextColor(accent);
        button.setFocusable(true);
        button.setContentDescription(description);
        return button;
    }

    /** Words on the bar itself that are not the message. */
    private int quiet() { return look == null ? palette.muted : look.boxLine; }

    /** The open chat's theme, or null for the usual look; its buttons follow in {@link #setAccent}. */
    void wear(ThemeLook next) {
        if (next == look) return;
        look = next;
        if (next == null) root.setBackground(null);
        else root.setBackgroundColor(next.box);
        int ground = next == null ? palette.surface : next.field, ink = next == null ? palette.ink : next.fieldInk;
        field.setColor(ground);
        input.setTextColor(ink);
        input.setHintTextColor(next == null ? palette.muted : next.fieldHint);
        contextRow.setBackgroundColor(ground);
        suggestions.setBackgroundColor(ground);
        contextText.setTextColor(ink);
        if (linkRow != null) linkRow.wear(ground, ink, next == null ? palette.muted : next.fieldHint);
        if (carried != null) carried.wear(ground, ink, next == null ? palette.muted : next.fieldHint);
        line.setTextColor(quiet());
        holdHint.setTextColor(quiet());
    }

    void setAccent(int color) {
        accent = color;
        cancelContext.setTextColor(color);
        if (linkRow != null) linkRow.leave.setTextColor(color);
        if (attach != null) for (TextView key : new TextView[]{attach, camera, gallery, emojis}) key.setTextColor(color);
        if (mic != null) {
            mic.setTextColor(color);
            record.color(color, quiet());
        }
        send.setTextColor(ready() && flow.canWrite() ? color : quiet());
        styleComposer();
    }

    /**
     * The recording state the voice-note host drives: true from the first sound until the message was sent or
     * deleted, also while it is only listened to. The composer lies under the bar for as long.
     */
    void voiceState(boolean isRecording) {
        boolean was = recording;
        recording = isRecording;
        if (mic == null) return;
        if (isRecording && !was) {
            closePanel();
            entry.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
            // The panel is closed, so the bar comes to lie right over the row above it.
            int tall = Math.max(entry.getHeight(), dp(64));
            LinearLayout.LayoutParams over = new LinearLayout.LayoutParams(-1, tall);
            over.topMargin = -tall;
            record.setLayoutParams(over);
            record.color(accent, quiet());
            if (hold.holding()) record.held(pressedX, pressedY);
            else {
                hideSoftInput();
                record.locked(mic);
            }
        } else if (!isRecording) {
            if (hold.holding()) {
                hold.ended();
                holdHint.setVisibility(View.GONE);
            }
            record.hide();
            entry.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_AUTO);
        }
        refreshMic();
        arrange();
        styleComposer();
        refreshPanel();
    }

    /** What the microphone heard just now, from 0 to 1, and the time so far. */
    void voiceHeard(float level, String elapsed) { if (recording && mic != null) record.heard(level, elapsed); }

    /** The recording ended and waits to be sent: its bars from 0 to 100, and how long it is. */
    void voiceReview(byte[] heights, String length) {
        if (!recording || mic == null) return;
        if (hold.holding()) {
            hold.ended();
            mic.setPressed(false);
            holdHint.setVisibility(View.GONE);
        }
        record.review(heights, length);
    }

    /** How far it has been played, from 0 to 1, and the time to show. */
    void voicePlays(boolean on, float part, String clock) { if (recording && mic != null) record.playing(on, part, clock); }

    /** The mic shows while the box is empty or a recording is in flight. */
    private void refreshMic() {
        if (mic == null) return;
        mic.setVisibility(flow.visible() && (recording || ready() && flow.canWrite() && !editing() && !carrying() && input.getText().length() == 0)
                ? View.VISIBLE : View.GONE);
    }

    /** Whether the mic control exists (an encrypted-capable inbox with a features host). */
    boolean hasVoice() { return mic != null; }

    /** The original picker or recorder must still belong to this exact open conversation. */
    long generation() { return flow.generation(); }
    boolean encrypted() { return flow.kind() == NativeSendFlow.Kind.ENCRYPTED; }

    boolean acceptsFile(String target, long opened) {
        return ready() && generation() == opened && !editing() && !recording && flow.canWrite(target);
    }

    /**
     * Whether the sticker tray belongs under this chat and composer generation. Unlike {@link #acceptsFile} it
     * stays true while a send is in flight, so that the tray is not dropped and read again after each one.
     */
    boolean offersStickers(String target, long opened) {
        return ready() && generation() == opened && !editing() && !recording && flow.reaches(target);
    }

    void onSent(Runnable listener) { sent = listener; }

    boolean sendSticker(String target, long opened, String source, String id, long expected) {
        return answered(acceptsFile(target, opened) && flow.submitSticker(target, source, id, expected, answering()));
    }

    /** The picture of the sticker that was just sent, to stand in the chat until the saved message does. */
    void showSent(android.graphics.drawable.Drawable picture) { if (picture != null) flow.showSent(picture); }

    boolean sendListedSticker(String target, long opened, long sticker) {
        return answered(acceptsFile(target, opened) && flow.submitListedSticker(target, sticker, answering()));
    }

    boolean sendFile(String target, long opened, NativeSendFlow.File file) {
        return answered(acceptsFile(target, opened) && flow.submitFile(target, file == null ? null : file.answering(answering())));
    }

    /** The message that what is sent next answers, or null. */
    /** Whether the next thing sent answers a message. */
    boolean replies() { return quote != null; }

    private String answering() { return quote == null ? null : quote.id; }

    /** The first thing sent takes the quote with it; text still in the box stays. */
    private boolean answered(boolean accepted) {
        if (accepted && panel != null) panel.lower();
        if (accepted && quote != null) {
            quote = null;
            changedDraft();
            updateMode();
        }
        return handedOver(accepted);
    }

    /** Whether {@code target} is still the chat on screen, whatever the connection did meanwhile. */
    boolean shows(String target) { return flow.shows(target); }

    /**
     * Where the person is, into the encrypted chat on screen. The connection may have been renewed while they looked
     * at a map, so only the chat must be the same; leaving it ends the question before this.
     */
    boolean sendLocation(String target, double latitude, double longitude) {
        return answered(acceptsFile(target, generation())
                && flow.submitLocation(target, latitude, longitude, answering()));
    }

    /** Whether {@code target} is still the chat of generation {@code opened}, open and connected. */
    boolean holds(String target, long opened) { return generation() == opened && flow.reaches(target); }

    /** Puts a file on its way into {@code queue}, with its row in the chat from now on. Null when it cannot be sent here now. */
    NativeSendFlow.Waiting make(String target, NativeSendFlow.Thing thing, String caption, Object picture,
            SendQueue queue, boolean slow, SendQueue.Maker maker) {
        if (!ready() || recording) return null;
        NativeSendFlow.Waiting row = queue.add(flow, target, thing, caption, answering(), picture, slow, maker);
        answered(row != null);
        return row;
    }

    private boolean handedOver(boolean accepted) {
        if (accepted && sent != null) sent.run();
        return accepted;
    }

    /** Whether a reaction can be sent into {@code target} now. */
    boolean canReact(String target) { return ready() && !recording && flow.canReact(target); }

    /** One reaction (empty removes it) as one request. Its outcome shows on the line under the box. */
    boolean react(String target, String messageId, String emoji) {
        return canReact(target) && flow.submitReaction(target, messageId, emoji);
    }

    boolean canBump(String target) { return ready() && !recording && flow.canBump(target); }

    /** Brings one message up again as one request. Its outcome shows on the line under the box. */
    boolean bump(String target, String messageId) {
        return handedOver(canBump(target) && flow.submitBump(target, messageId));
    }

    /** Whether one of the account's own messages in {@code target} can be edited or unsent now. */
    boolean canModify(String target) { return ready() && !recording && flow.canModify(target); }

    /** Unsend one of the account's own messages as one request. Its outcome shows on the line under the box. */
    boolean unsend(String target, String messageId) {
        return canModify(target) && flow.submitUnsend(target, messageId);
    }

    /** True while the box is editing a message rather than composing a new one. */
    boolean editing() { return editTarget != null; }

    void startReply(NativeInbox.Message message) {
        if (message.unsent || !canReact(message.threadId)) return;
        cancelEdit();
        quote = NativeInboxCompose.Reply.from(message);
        changedDraft();
        updateMode();
        focusInput();
    }

    boolean cancelMode() {
        if (editing()) { cancelEdit(); return true; }
        if (quote == null) return false;
        quote = null;
        changedDraft();
        updateMode();
        return true;
    }

    private static final class QuotedTile extends ImageView implements PhotoRuns.Cell {
        QuotedTile(Context context) { super(context); }
    }

    private void pictureReply() {
        NativeInbox.Message original = editing() || features == null ? null : QuotedPicture.original(quote, null, thread);
        if (original == null && contextPicture == null) return;
        if (contextPicture == null) {
            contextPicture = new QuotedTile(context);
            contextPicture.setScaleType(ImageView.ScaleType.CENTER_CROP);
            contextPicture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            GradientDrawable round = new GradientDrawable();
            round.setCornerRadius(dp(8));
            round.setColor(palette.divider);
            contextPicture.setBackground(round);
            contextPicture.setClipToOutline(true);
            LinearLayout.LayoutParams first = new LinearLayout.LayoutParams(dp(40), dp(40));
            first.setMarginEnd(dp(12));
            contextRow.addView(contextPicture, 0, first);
        }
        boolean shown = original != null && features.preview(contextPicture, original, dp(40), features.mediaStamp(original));
        if (!shown) {
            contextPicture.setTag(null);
            contextPicture.setImageDrawable(null);
        }
        contextPicture.setVisibility(shown ? View.VISIBLE : View.GONE);
    }

    void namesAuthors(java.util.function.Function<NativeInboxCompose.Reply, String> author) { this.author = author; }

    /** Writes the line over the box again, as once the open messages are read and can name someone. */
    void nameReply() {
        String line = editing() ? "Editing message" : quote == null ? "" : replying() + "\n" + quote.excerpt;
        if (line.contentEquals(contextText.getText())) return;
        int end = line.indexOf('\n');
        if (end < 0) {
            contextText.setText(line);
            return;
        }
        // Who is answered stands out from what they said.
        android.text.SpannableString shown = new android.text.SpannableString(line);
        shown.setSpan(new android.text.style.StyleSpan(Typeface.BOLD), 0, end, 0);
        contextText.setText(shown);
    }

    private String replying() {
        String name = author.apply(quote);
        return name == null || name.trim().isEmpty() ? "Replying" : "Replying to " + name.trim();
    }

    private void updateMode() {
        boolean active = editing() || quote != null;
        nameReply();
        pictureReply();
        cancelContext.setContentDescription(editing() ? "Cancel edit message" : "Cancel reply");
        if (active && contextRow.getVisibility() != View.VISIBLE && features != null) features.appear(contextRow);
        contextRow.setVisibility(active ? View.VISIBLE : View.GONE);
        sendLabel();
        refreshPanel();
    }

    /** Only an encrypted chat: a plain one has its cards made by the server. Names in a text leave it without. */
    private void linkChanged() {
        if (linkRow == null) return;
        linkRow.text(ready() && encrypted() && !editing() && !carrying() && mentions.isEmpty() ? input.getText().toString() : null);
    }

    /** Turns the emoticon before a space or sign just typed into its emoji, or back when that is deleted at once. */
    private boolean turned() {
        String now = input.getText().toString(), deleted = afterDelete, signs = given;
        int at = givenAt, end = typed;
        afterDelete = null;
        if (deleted != null && deleted.equals(now)) {
            swap(at, givenEnd, signs, at + signs.length());
            return true;
        }
        return end > 0 && end == input.getSelectionEnd() && turn(now, end, true);
    }

    /** Turns the emoticon that ends at {@code end}, or one character before that when it is {@code closed}. */
    private boolean turn(String now, int end, boolean closed) {
        if (features == null || !features.emoticons()) return false;
        String found = NativeWords.emoticonNative(now.substring(0, end), closed);
        if (found == null) return false;
        String emoji = found.substring(1);
        int to = closed ? end - 1 : end, from = to - found.charAt(0);
        // A name can end in one.
        for (Mentions.Span span : mentions) if (span.start < to && span.end() > from) return false;
        swap(from, to, emoji, end + emoji.length() - (to - from));
        if (closed) {
            given = now.substring(from, end);
            givenAt = from;
            givenEnd = from + emoji.length();
            afterDelete = now.substring(0, from) + emoji + now.substring(end);
        }
        return true;
    }

    private void swap(int from, int to, String words, int cursor) {
        turning = true;
        try { input.getText().replace(from, to, words); }
        finally { turning = false; }
        input.setSelection(cursor);
        // An emoji is as long as ":)", so the keyboard is not told by the cursor. It would delete half of it.
        input.post(() -> {
            InputMethodManager keyboard = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
            if (keyboard == null) return;
            if (android.os.Build.VERSION.SDK_INT >= 33) keyboard.invalidateInput(input);
            else keyboard.restartInput(input);
        });
    }

    private void replaceInput(String value) {
        afterDelete = null;
        replacing = true;
        try { input.setText(value); }
        finally { replacing = false; }
        // Replaced text names nobody until the caller puts its own names back.
        mentions = new ArrayList<>();
        styled = false;
        hideSuggestions();
    }

    private void restyle() {
        if (mentions.isEmpty() && !styled) return;
        MentionStyle.restyle(input.getText(), mentions);
        styled = !mentions.isEmpty();
    }

    private void restoreMentions(List<Mentions.Span> saved) {
        mentions = Mentions.valid(input.getText(), saved);
        restyle();
    }

    /** Offers names for the "@" being typed. The members are read once per "@". */
    private void suggest() {
        Mentions.Query query = query();
        if (query == null) {
            hideSuggestions();
            return;
        }
        String wanted = flow.generation() + ":" + query.start;
        if (!wanted.equals(membersFor)) {
            membersFor = wanted;
            members = new ArrayList<>();
            features.mentionCandidates(thread, found -> {
                if (!wanted.equals(membersFor)) return;
                members = found;
                showSuggestions();
            });
        }
        showSuggestions();
    }

    private Mentions.Query query() {
        if (features == null || editing() || !ready() || !flow.visible() || mentions.size() >= Mentions.MAX) return null;
        return Mentions.query(input.getText(), input.getSelectionEnd(), mentions);
    }

    private void showSuggestions() {
        Mentions.Query query = query();
        suggestions.removeAllViews();
        if (query != null) {
            for (Mentions.Member member : Mentions.matching(members, query.text)) {
                View row = suggestion(member);
                suggestions.addView(row, new LinearLayout.LayoutParams(-1, -2));
            }
        }
        suggestions.setVisibility(suggestions.getChildCount() == 0 ? View.GONE : View.VISIBLE);
    }

    private static final String EVERYONE = "Mention everyone in this chat";

    /** One person with their picture, and their own name under a nickname. Everyone has the chat's picture. */
    private View suggestion(Mentions.Member member) {
        boolean everyone = member.id.equals(Mentions.EVERYONE_ID);
        LinearLayout row = new LinearLayout(context) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(48));
        row.setPadding(dp(16), dp(4), dp(16), dp(4));
        row.setFocusable(true);
        String under = everyone ? EVERYONE : member.alias.equals(member.name) ? "" : member.alias;
        row.setContentDescription(everyone ? EVERYONE : "Mention " + member.name + (under.isEmpty() ? "" : ", " + under));
        ScreenParts.touchable(row);
        row.setOnClickListener(v -> choose(member));
        TextView picture = new TextView(context);
        picture.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        InitialDrawable.fill(picture, everyone ? thread : member.id, member.name);
        features.avatar(picture, everyone ? thread : NativeInboxAdapter.PERSON + member.id);
        row.addView(picture, new LinearLayout.LayoutParams(dp(32), dp(32)));
        LinearLayout names = new LinearLayout(context);
        names.setOrientation(LinearLayout.VERTICAL);
        names.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        names.addView(suggested(everyone ? Mentions.label(member) : member.name, 16, look == null ? palette.ink : look.fieldInk));
        if (!under.isEmpty())
            names.addView(suggested(under, 12, look == null ? palette.muted : look.fieldHint));
        LinearLayout.LayoutParams beside = new LinearLayout.LayoutParams(0, -2, 1);
        beside.setMarginStart(dp(12));
        row.addView(names, beside);
        return row;
    }

    private TextView suggested(String name, int size, int color) {
        TextView view = ScreenParts.text(context, name, size, color);
        view.setMaxLines(1);
        view.setEllipsize(android.text.TextUtils.TruncateAt.END);
        return view;
    }

    private void hideSuggestions() {
        membersFor = null;
        members = new ArrayList<>();
        suggestions.removeAllViews();
        suggestions.setVisibility(View.GONE);
    }

    private void choose(Mentions.Member member) {
        Mentions.Query query = query();
        if (query == null) {
            hideSuggestions();
            return;
        }
        String label = Mentions.label(member, query.text);
        inserting = true;
        try { input.getText().replace(query.start, query.end, label + " "); }
        finally { inserting = false; }
        List<Mentions.Span> next = new ArrayList<>(mentions);
        next.add(new Mentions.Span(query.start, member.id, label));
        restoreMentions(next);
        input.setSelection(query.start + label.length() + 1);
        hideSuggestions();
    }

    private void focusInput() {
        if (panelOpen()) panel.toKeyboard();
        showKeyboard();
    }

    /** Hides the keyboard and leaves the cursor where it is. */
    private void hideSoftInput() {
        InputMethodManager keyboard = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
        if (keyboard != null) keyboard.hideSoftInputFromWindow(input.getWindowToken(), 0);
    }

    private void showKeyboard() {
        if (input.requestFocus()) {
            InputMethodManager keyboard = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
            if (keyboard != null) keyboard.showSoftInput(input, InputMethodManager.SHOW_IMPLICIT);
        }
    }

    /** Raises the keyboard once a window over the chat, such as the viewer, has gone. */
    void keyboardOnReturn() {
        if (input.hasWindowFocus()) {
            showKeyboard();
            return;
        }
        android.view.ViewTreeObserver.OnWindowFocusChangeListener[] once = {null};
        once[0] = focused -> {
            if (!focused) return;
            input.getViewTreeObserver().removeOnWindowFocusChangeListener(once[0]);
            input.post(() -> { if (quote != null) showKeyboard(); });
        };
        input.getViewTreeObserver().addOnWindowFocusChangeListener(once[0]);
    }

    void hideKeyboard() {
        if (!input.hasFocus()) return;
        InputMethodManager keyboard = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
        if (keyboard != null) keyboard.hideSoftInputFromWindow(input.getWindowToken(), 0);
        input.clearFocus();
    }

    /** An edit temporarily takes over the box. The draft and its quote remain in this conversation. */
    void startEdit(String messageId, String text) {
        if (!canModify(thread) || recording || messageId == null || messageId.isEmpty()) return;
        flow.pauseTyping();
        if (!editing()) {
            previousDraft = input.getText().toString();
            previousMentions = mentions;
        }
        editTarget = messageId;
        replaceInput(text == null ? "" : text);
        input.setSelection(input.getText().length());
        updateMode();
        focusInput();
    }

    void cancelEdit() {
        if (!editing()) return;
        editTarget = null;
        replaceInput(previousDraft);
        restoreMentions(previousMentions);
        previousDraft = null;
        previousMentions = null;
        input.setSelection(input.getText().length());
        updateMode();
    }

    void setQuickEmoji(String value) {
        String next = EmojiText.shortcut(value) ? value : LIKE;
        if (quickEmoji.equals(next)) return;
        quickEmoji = next;
        sendLabel();
    }

    /** An empty editor offers the chat emoji. An empty edit can never send one. */
    private void sendLabel() {
        boolean editing = editTarget != null;
        if (carried != null) {
            carried.shows(flow.visible() ? thread : null);
            carried.view().setVisibility(carrying() ? View.VISIBLE : View.GONE);
            String hint = carrying() ? "Add a caption" : "Message";
            if (input.getHint() == null || !hint.contentEquals(input.getHint())) input.setHint(hint);
        }
        boolean like = !editing && input.getText().length() == 0 && !carrying();
        String label = editing ? "Save edit" : like ? quickEmoji : "Send";
        if (!label.contentEquals(send.getText())) send.setText(label);
        send.setTextSize(like ? 23 : 16);
        send.setContentDescription(editing ? "Save the edited message"
                : like ? "Send " + quickEmoji : "Send");
        refreshMic();
        arrange();
        styleComposer();
    }

    private void styleComposer() {
        if (features == null || send == null || send.getLayoutParams() == null) return;
        boolean folded = folded(), open = panelOpen();
        features.styleComposer(folded ? null : attach, open ? null : emojis, mic, send, recording,
                input.getText().length() > 0 || carrying(), editing());
        features.styleTools(camera, gallery);
        if (folded) features.styleFold(attach);
        if (open) features.styleKeyboardKey(emojis);
    }

    /** True while the bar is shown. */
    boolean visible() { return flow.visible(); }

    /** The rows to draw at the end of the chat, given which saved messages its page shows. */
    List<NativeSendFlow.Waiting> waiting(java.util.function.Predicate<String> shows) {
        List<NativeSendFlow.Waiting> rows = flow.waiting(shows, (id, picture) -> {
            if (picture instanceof android.graphics.drawable.Drawable)
                features.sentPicture(flow.openThread(), id, (android.graphics.drawable.Drawable) picture);
        });
        armExpiry();
        return rows;
    }

    void arrived(List<NativeInbox.Message> page, java.util.function.Predicate<NativeInbox.Message> mine) {
        flow.arrived((words, since) -> {
            for (NativeInbox.Message message : page)
                if (message.timestampMs >= since && words.equals(message.body) && mine.test(message)) return true;
            return false;
        });
    }

    boolean canRetry(NativeSendFlow.Waiting row) { return ready() && !recording && flow.canRetry(row); }
    void retry(NativeSendFlow.Waiting row) { if (canRetry(row)) handedOver(flow.retry(row)); }
    void discard(NativeSendFlow.Waiting row) { flow.discard(row); }

    /** One timer for the rows that wait for a saved message. */
    private void armExpiry() {
        root.removeCallbacks(expireRows);
        long wait = flow.nextExpiry();
        if (wait >= 0) root.postDelayed(expireRows, Math.max(1, wait));
    }

    /** Whether the chat on screen draws those rows. While it does, their progress is not written here. */
    void drawn(boolean shown) {
        if (flow.drawn(shown)) showLine();
    }

    /** Cover the entry controls without detaching the editor or retiring its draft. */
    void choosing(boolean active) {
        choosing = active;
        if (active) {
            // The panel hides with the composer and keeps its height, so the list does not move under a held message.
            if (panel != null) panel.hold();
            flow.pauseTyping();
            flushDraft();
        }
        root.setVisibility(flow.visible() && !choosing ? View.VISIBLE : View.GONE);
        showHeld();
    }

    private void showHeld() {
        String reason = flow.held();
        // The result of a send made before the chat moved stays readable.
        if (reason != null && !flow.line().isEmpty()) reason += "\n" + flow.line();
        showRestrictedLine();
        if (held == null) {
            if (reason == null) {
                showHeldChoices();
                return;
            }
            held = new TextView(context);
            held.setTextSize(14);
            held.setTextColor(palette.muted);
            held.setGravity(Gravity.CENTER);
            held.setPadding(dp(16), dp(16), dp(16), dp(16));
            held.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            parent.addView(held, new LinearLayout.LayoutParams(-1, -2));
        }
        if (reason != null && !reason.contentEquals(held.getText())) held.setText(reason);
        held.setVisibility(reason != null && !choosing ? View.VISIBLE : View.GONE);
        showHeldChoices();
    }

    private void showHeldChoices() {
        NativeSendFlow.Kind kind = flow.kind();
        boolean offered = features != null && !choosing && flow.held() != null
                && (kind == NativeSendFlow.Kind.REQUEST || kind == NativeSendFlow.Kind.SPAM
                || kind == NativeSendFlow.Kind.BLOCKED);
        // Keep what is shown until the check in progress says whether the chat is still held.
        if (offered && flow.checking()) return;
        String wanted = offered ? thread + " " + kind + " " + flow.generation() : null;
        if (Objects.equals(wanted, heldChoicesFor)) return;
        heldChoicesFor = wanted;
        if (heldChoices != null) heldChoices.removeAllViews();
        if (wanted == null) return;
        if (heldChoices == null) {
            heldChoices = new LinearLayout(context);
            heldChoices.setOrientation(LinearLayout.VERTICAL);
            parent.addView(heldChoices, new LinearLayout.LayoutParams(-1, -2));
        }
        // A fresh column each time, so a slow read for an earlier chat fills one that is no longer shown.
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        heldChoices.addView(column, new LinearLayout.LayoutParams(-1, -2));
        String of = thread;
        features.heldActions(of, column, () -> {
            if (heldChanged != null) heldChanged.accept(of);
        });
    }

    /** Only where the composer is: a held chat says why it cannot be written in instead. */
    private void showRestrictedLine() {
        String wanted = features != null && !choosing && flow.visible() && flow.held() == null ? thread : null;
        if (Objects.equals(wanted, restrictedFor)) return;
        restrictedFor = wanted;
        restricted.removeAllViews();
        if (wanted == null) return;
        // A fresh column each time, as for the held choices.
        LinearLayout column = new LinearLayout(context);
        column.setOrientation(LinearLayout.VERTICAL);
        restricted.addView(column, new LinearLayout.LayoutParams(-1, -2));
        features.restrictedLine(wanted, column, () -> {
            if (heldChanged != null) heldChanged.accept(wanted);
        });
    }

    /** Told after a change made from the held choices was confirmed. */
    void onHeldChange(Consumer<String> listener) { heldChanged = listener; }

    /** Reads the held chat again, after something about it changed. */
    void refreshHeld() {
        if (heldChoices != null) heldChoices.removeAllViews();
        heldChoicesFor = null;
        restricted.removeAllViews();
        restrictedFor = null;
        showHeld();
    }

    String notice() {
        if (!flow.online()) return flow.canWrite() ? NativeInboxAdapter.LATER
                : (encrypted() ? "End-to-end encrypted" : "No end-to-end encryption") + " · Sending unavailable";
        return encrypted() ? ENCRYPTED_NOTICE : "";
    }

    void open(String threadId) {
        leaveThread();
        thread = threadId;
        flow.open(threadId);
    }

    private boolean ready() { return loaded && slot != null && slot.current(); }

    private Draft draft() {
        return new Draft(editing() ? previousDraft : input.getText().toString(), quote,
                Mentions.encode(editing() ? previousMentions : mentions));
    }

    private void bindDraft() {
        final ChatDrafts.Slot opened = drafts.open(flow.kind(), thread);
        slot = opened;
        draftKind = flow.kind();
        draftNotice = "Loading draft…";
        input.setHint("Message");
        inputLabel = encrypted() ? "Write an encrypted message" : "Write a message";
        opened.read(saved -> {
            if (opened != slot) return;
            if (saved == null || !opened.current()) {
                draftNotice = "Couldn’t open this draft. Reopen the chat to try again.";
            } else {
                loaded = true;
                mayHaveSaved = !saved.empty();
                draftNotice = "";
                quote = saved.quote;
                replaceInput(saved.text);
                restoreMentions(Mentions.decode(saved.mentions, saved.text));
                input.setSelection(saved.text.length());
                updateMode();
            }
            render();
        });
    }

    private void changedDraft() {
        if (!loaded) return;
        dirty = true;
        input.removeCallbacks(saveLater);
        input.postDelayed(saveLater, 600);
    }

    /** Writes an unsaved draft now. */
    void flushDraft() {
        input.removeCallbacks(saveLater);
        if (!dirty || !ready()) return;
        Draft value = draft();
        dirty = false;
        if (value.empty() && !mayHaveSaved) return;
        mayHaveSaved = true; // Includes queued or uncertain writes, even while callbacks are outstanding.
        final long version = ++writeVersion;
        slot.write(value, ok -> {
            if (writeVersion != version) return;
            if (ok) mayHaveSaved = !value.empty();
            else dirty = true;
            draftNotice = ok ? "" : "Couldn’t save this draft on this device.";
            render();
        });
    }

    private void leaveThread() {
        dropHold();
        if (recording && features != null) features.voiceDiscard();
        closePanel();
        releaseDraft();
        thread = null;
    }

    private void releaseDraft() {
        input.removeCallbacks(saveLater);
        ++writeVersion;
        if (dirty && ready()) {
            Draft current = draft();
            if (!current.empty() || mayHaveSaved) slot.write(current, ignored -> {});
        }
        if (slot != null) slot.close();
        slot = null;
        draftKind = null;
        draftNotice = "";
        loaded = dirty = mayHaveSaved = false;
        editTarget = previousDraft = null;
        previousMentions = null;
        quote = null;
        updateMode();
        replaceInput("");
    }

    /** Another screen took this chat's draft. Read it afresh, and own it from here on. */
    void reclaim() {
        if (slot == null || slot.current()) return;
        releaseDraft();
        render();
    }

    /** The conversation was closed. */
    void close() { leaveThread(); flow.close(); }

    /** Asks the session for news about the request in flight. */
    void refresh() {
        flow.expireTyping(System.nanoTime() / 1_000_000L);
        flow.refresh();
        // A recording goes on over a lost connection, and is sent with the next.
        if (thread != null && flow.needsCheck(thread) && !recording) {
            flow.recheck(thread);
        } else if (online != flow.online() || loaded && !slot.current() && input.isEnabled()) {
            if (!flow.online()) {
                flow.pauseTyping();
                if (recording && features != null && !flow.canWrite()) features.voiceDiscard();
            }
            render();
        }
    }

    void pauseTyping() {
        dropHold();
        flow.pauseTyping();
        flushDraft();
    }

    /** Removes the bar for good. A request in flight keeps being tracked by the session, not by this view. */
    void dispose() {
        leaveThread();
        flow.close();
        root.removeCallbacks(expireRows);
        submittedQuotes.clear();
        replaceInput("");
        input.setEnabled(false);
        root.setVisibility(View.GONE);
    }

    private void press() { press(0); }

    /** A tap, or with a {@code size} the quick reaction held to that size. */
    private void press(int size) {
        // What was held is what goes: a chat or a symbol that changed meanwhile sends nothing.
        if (size > 0 && (!sizes() || flow.generation() != sizedIn || !quickEmoji.equals(sizedEmoji))) return;
        if (!ready() || recording || choosing || !(editing() ? flow.canSend() : flow.canWrite())) return;
        // The last one has nothing typed after it.
        if (editTarget == null) turn(input.getText().toString(), input.getText().length(), false);
        String text = input.getText().toString();
        if (editTarget != null) {
            // An edit needs text; an empty box saves nothing. One press, one request, never repeated.
            if (text.trim().isEmpty()) return;
            if (flow.submitEdit(thread, editTarget, text)) {
                cancelEdit();
                InputMethodManager keyboard = (InputMethodManager) context.getSystemService(Context.INPUT_METHOD_SERVICE);
                if (keyboard != null) keyboard.hideSoftInputFromWindow(input.getWindowToken(), 0);
            }
            return;
        }
        if (carrying()) {
            String left = carried.send(text.trim());
            if (left == null) return;
            // What none of the files could carry follows them as a message of its own.
            if (left.isEmpty() || !submitDraft(text, 0)) {
                if (left.isEmpty()) replaceInput("");
                changedDraft();
            }
            quietUntil = flow.clock.getAsLong() + DOUBLE_TAP_MS;
            render();
            return;
        }
        if (!text.isEmpty() && text.trim().isEmpty()) return;
        boolean symbol = text.isEmpty();
        long now = flow.clock.getAsLong();
        // Sending empties the box, which turns the key into the quick reaction under the finger.
        if (symbol && size == 0 && now < quietUntil) return;
        input.removeCallbacks(saveLater);
        if (!submitDraft(symbol ? quickEmoji : text, size)) return;
        if (!symbol) quietUntil = now + DOUBLE_TAP_MS;
        if (mayHaveSaved) eraseSaved();
    }

    /**
     * Takes a submitted text off the disk, after every older save, so that it is not offered again. Should
     * that fail, the next save of the box replaces it.
     */
    private void eraseSaved() {
        final long version = ++writeVersion;
        slot.write(Draft.EMPTY, ok -> {
            if (version != writeVersion) return;
            if (ok) mayHaveSaved = false;
            else changedDraft();
        });
    }

    private boolean submitDraft(String text, int size) {
        // The quick emoji sent from an empty box names nobody.
        List<Mentions.Span> named = Mentions.valid(text, mentions);
        LinkDraft.Card card = linkRow == null ? null : linkRow.card();
        if (size > 0 ? quote == null && flow.submitLarge(thread, text, size)
                : quote == null ? flow.submit(text, named, card) : flow.submitReply(thread, quote.id, text, named, card)) {
            dirty = false;
            draftNotice = "";
            if (quote != null) submittedQuotes.put(quote.id, quote);
            quote = null;
            replaceInput("");
            updateMode();
            // The keyboard stays for the next message.
            handedOver(true);
            return true;
        }
        changedDraft();
        return false;
    }

    private void render() {
        boolean visible = flow.visible();
        online = flow.online();
        // A route change retires the old editor before loading any new draft.
        // Rechecking an unchanged route keeps the selection and IME composition.
        if (slot != null && draftKind != flow.kind()) {
            releaseDraft();
        }
        root.setVisibility(visible && !choosing ? View.VISIBLE : View.GONE);
        showHeld();
        if (visible && slot == null) bindDraft();
        // Text of a failed send stays with the flow until this screen owns the draft again.
        boolean owns = loaded && slot.current();
        if (owns && (input.getText().length() > 0 || quote != null || editing())) flow.parkRestore();
        List<Mentions.Span> names = flow.restoredMentions();
        String restored = owns ? flow.takeRestore() : null;
        String replyId = owns ? flow.takeRestoredReply() : null;
        if (restored != null && input.getText().length() == 0 && quote == null && !editing()) {
            replaceInput(restored);
            restoreMentions(names);
            input.setSelection(restored.length());
            if (replyId != null) {
                quote = submittedQuotes.getOrDefault(replyId, new NativeInboxCompose.Reply(replyId, "", "Original message"));
                updateMode();
            }
            changedDraft();
        }
        if (!flow.sending() && (loaded || !visible)) submittedQuotes.clear();
        if (!ready() || !visible || editing()) hideSuggestions();
        showLine();
        boolean enabled = ready() && (editing() ? flow.canSend() : flow.canWrite());
        input.setEnabled(ready());
        if (emojis != null) emojis.setEnabled(ready());
        if (!visible) closePanel();
        send.setEnabled(enabled);
        send.setTextColor(enabled ? accent : quiet());
        sendLabel();
        linkChanged();
        refreshPanel();
        changed.run();
    }

    /** The line above the box. A screen reader is given each send's progress once, written there or not. */
    private void showLine() {
        String progress = flow.progress();
        boolean fresh = flow.hear();
        String text = flow.line();
        if (!draftNotice.isEmpty()) text = text.isEmpty() ? draftNotice : text + "\n" + draftNotice;
        if (loaded && !slot.current()) text = "This draft is open in another screen. Reopen the chat.";
        if (!text.contentEquals(line.getText())) {
            // Written after the row has gone, the same words were already said.
            line.setAccessibilityLiveRegion(!fresh && text.equals(progress)
                    ? View.ACCESSIBILITY_LIVE_REGION_NONE : View.ACCESSIBILITY_LIVE_REGION_POLITE);
            line.setText(text);
        }
        line.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
        if (fresh && flow.quiet()) root.announceForAccessibility(progress);
    }

    private int dp(float value) { return Math.round(value * density); }
}
