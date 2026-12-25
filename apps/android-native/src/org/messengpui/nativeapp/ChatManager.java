package org.messengpui.nativeapp;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.text.style.ForegroundColorSpan;
import android.util.Log;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.view.Window;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import android.widget.Toast;
import java.io.File;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.function.BiConsumer;
import java.util.function.Consumer;
import java.util.function.LongConsumer;
import java.util.function.UnaryOperator;
import java.util.function.IntConsumer;

/**
 * The dialogs for renaming, muting, leaving, deleting, blocking and creating chats, the choices under a
 * held chat, and the members screen. One instance per inbox screen. Names are never logged or saved here.
 */
final class ChatManager implements ChatManageFlow.Port, ChatManageFlow.Screen {
    /** The activity result of the group photo picker. */
    static final int PICK_PHOTO = 75;
    private final Activity activity;
    private final String account, path;
    private final Palette palette;
    private final BiConsumer<TextView, String> avatar;
    /** For the people picker, which must not fetch a picture. */
    private final BiConsumer<TextView, String> savedAvatar;
    private ThemeScreen catalogue;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private ChatManageFlow flow;
    /** What carries a command out: this class, except in the sample app. */
    private ChatManageFlow.Port port = this;
    /** Chats whose deletion this screen has seen confirmed. */
    private final Set<String> deleted = new HashSet<>();
    private final List<ChatManageFlow.Member> members = new ArrayList<>();
    private AlertDialog question;
    private Dialog memberScreen, picker;
    private BaseAdapter memberAdapter;
    private String memberThread;
    /** Whether the member list offers nicknames, and whether it is a chat without encryption. */
    private boolean memberNicknames, memberPlain;
    private boolean memberRuns;
    private Consumer<String> openGroup;
    /** Opens a member's page: ID, then what the group calls them. */
    private BiConsumer<String, String> openPerson;
    private Runnable changed;
    private long requestedOn;
    /** The last request's outcome is in the session status, not with the chat commands. */
    private boolean requestedSend;
    private boolean disposed;
    private PeopleScreen blockedScreen, restrictedScreen, cardScreen;
    /** Messenger's own blocked list as pairs of ID and name, once it has answered; null when that failed. */
    private String[] messengerBlocked;
    private boolean messengerAnswered;
    private Dialog linkScreen;
    /** The group whose photo is being picked. */
    private String photoThread;

    ChatManager(Activity activity, String account, Palette palette, BiConsumer<TextView, String> avatar,
            BiConsumer<TextView, String> savedAvatar) {
        this.savedAvatar = savedAvatar;
        this.activity = activity;
        this.account = account;
        this.palette = palette;
        this.avatar = avatar;
        this.path = new File(activity.getNoBackupFilesDir(), "web-inbox-" + account + ".sqlite").getPath();
        this.flow = flow(this);
    }

    private ChatManageFlow flow(ChatManageFlow.Port through) {
        return new ChatManageFlow(through, new NewMessageFlow.Timer() {
            public long now() { return SystemClock.elapsedRealtime(); }
            public void post(Runnable task, long delayMs) { main.postDelayed(task, delayMs); }
            public void cancel(Runnable task) { main.removeCallbacks(task); }
        }, this);
    }

    /** For the sample app, which has no session: made-up answers around the real port. */
    void answers(UnaryOperator<ChatManageFlow.Port> around) {
        flow.close();
        port = around.apply(this);
        flow = flow(port);
    }

    void dispose() {
        disposed = true;
        flow.close();
        dismiss(question);
        dismiss(memberScreen);
        dismiss(picker);
        dismiss(linkScreen);
        if (blockedScreen != null) blockedScreen.dismiss();
        if (restrictedScreen != null) restrictedScreen.dismiss();
        if (cardScreen != null) cardScreen.dismiss();
        worker.shutdownNow();
    }

    private static void dismiss(Dialog dialog) {
        if (dialog != null && dialog.isShowing()) dialog.dismiss();
    }

    private boolean usable() {
        return !disposed && !activity.isFinishing() && !activity.isDestroyed() && !MessengerSyncState.signingOut;
    }

    boolean deleted(String thread) { return deleted.contains(thread); }

    void removalKind(String thread, IntConsumer done) {
        background(() -> NativeWebSession.removalKindNative(path, account, thread), 0,
                kind -> {
                    if (kind == NativeWebSession.REMOVE_ACCOUNT && !sendingAllowed()) done.accept(0);
                    // In an encrypted chat it is "for you" too when our other devices will be told.
                    else if (kind == NativeWebSession.REMOVE_DEVICE && tells(otherDevices()))
                        done.accept(NativeWebSession.REMOVE_ACCOUNT);
                    else done.accept(kind);
                });
    }

    /** The route is read again: a menu's label does not say which kind of chat this is. */
    void removeMessage(String thread, String id) {
        if (!usable()) return;
        background(() -> NativeWebSession.removalKindNative(path, account, thread), 0, kind -> {
            if (kind == NativeWebSession.REMOVE_ACCOUNT) {
                flow.start(ChatManageFlow.Command.removeMessage(thread, id), null);
            } else if (kind == NativeWebSession.REMOVE_DEVICE) {
                int others = otherDevices();
                flow.start(ChatManageFlow.Command.removeSealed(thread, id,
                        tells(others) && !id.startsWith("mid."), others), null);
            }
        });
    }

    /** 0 when the account is known to have no other device, 1 when it has, -1 when not known. */
    private int otherDevices() {
        long session = handle();
        if (session == 0) return -1;
        try { return NativeWebSession.otherDevicesNative(session); }
        catch (RuntimeException | LinkageError unavailable) { return -1; }
    }

    /** Whether a removal made now would be told to our other devices. */
    private boolean tells(int others) {
        return others != 0 && sendingAllowed() && handle() != 0
                && MessengerSyncState.get().canSend(NativeSendFlow.Kind.ENCRYPTED);
    }

    /** Whether an encrypted chat offers Pin or Unpin for this message now. */
    void sealedPin(String thread, String id, Consumer<Boolean> done) {
        background(() -> NativeChatManager.sealedPinNative(path, account, thread, id), false,
                may -> done.accept(may && sendingAllowed()));
    }

    void pin(String thread, String id, boolean pin) {
        if (usable()) flow.start(ChatManageFlow.Command.pin(thread, id, pin), null);
    }

    private <T> void background(Callable<T> work, T fallback, Consumer<T> done) {
        try {
            worker.execute(() -> {
                T value;
                try {
                    value = work.call();
                } catch (Exception | LinkageError unavailable) {
                    value = fallback;
                }
                T result = value;
                main.post(() -> { if (usable()) done.accept(result); });
            });
        } catch (RejectedExecutionException closing) {
            // The screen is gone.
        }
    }

    /** The saved chat, or null when it cannot be read. */
    void load(String thread, Consumer<ChatManageFlow.Chat> done) {
        boolean[] gone = { false };
        background(() -> {
            ChatManageFlow.Chat chat = ChatManageFlow.Chat.parse(NativeChatManager.infoNative(path, account, thread));
            // An encrypted chat's deletion keeps what the chat is, so that a new message can be filed.
            gone[0] = chat != null && chat.encrypted && NativeWebSession.deletedChatNative(path, account, thread);
            return chat;
        }, null, chat -> {
                    // A deleted chat that a new message brought back is a chat again.
                    if (chat != null && !gone[0]) deleted.remove(thread);
                    done.accept(chat);
                });
    }

    private void ask(AlertDialog next) {
        dismiss(question);
        if (!usable()) return;
        question = next;
        next.show();
    }

    /**
     * The people the account blocked, each with Unblock: the saved ones at once, then Messenger's own list when
     * that arrives. Asking Messenger only reads, so it needs no switch.
     */
    void showBlocked() {
        if (!usable()) return;
        messengerBlocked = null;
        messengerAnswered = false;
        blockedPeople(people -> {
            if (blockedScreen != null) blockedScreen.dismiss();
            blockedScreen = new PeopleScreen(activity, palette, avatar, PeopleScreen.Kind.BLOCKED, person -> {
                if (usable()) flow.start(ChatManageFlow.Command.unblockPerson(person.id,
                        person.name.isEmpty() ? "this person" : person.name), null);
            }, null);
            blockedScreen.show(people);
            askMessengerForBlocked(blockedScreen);
        });
    }

    /** One read on the worker, which the native side keeps to once a minute. */
    private void askMessengerForBlocked(PeopleScreen screen) {
        long session = handle();
        final String[] why = {""};
        background(() -> {
            if (session == 0) return null;
            String[] found = NativeCatalog.blockedNative(session);
            String[] kind = found == null ? NativeCatalog.blockedWhyNative(session) : null;
            if (kind != null && kind.length == 1) why[0] = kind[0];
            return found;
        }, null, answer -> {
            if (screen != blockedScreen || !screen.showing()) return;
            messengerBlocked = answer;
            messengerAnswered = true;
            blockedPeople(people -> {
                if (screen != blockedScreen) return;
                SavedPeople.Blocked blocked = SavedPeople.mergeBlocked(people, answer);
                screen.loaded(blocked);
                Log.i("MessengerBlocked", SavedPeople.blockedCounts(people.size(), blocked)
                        + (why[0].isEmpty() ? "" : " why=" + why[0]));
            });
        });
    }

    /** The saved people again, joined with Messenger's list once it has answered. */
    private void refreshBlocked(PeopleScreen screen) {
        blockedPeople(people -> {
            if (screen != blockedScreen) return;
            if (messengerAnswered) screen.loaded(SavedPeople.mergeBlocked(people, messengerBlocked));
            else screen.update(people);
        });
    }

    private void blockedPeople(Consumer<List<SavedPeople.Person>> done) {
        background(() -> NativeChatManager.blockedNative(path, account), null, read -> {
            if (read == null) status("Blocked people cannot be read right now.");
            else done.accept(SavedPeople.parse(read));
        });
    }

    /**
     * The people the account restricted, each with Unrestrict; a tap on a name opens their chat
     * through {@code open}.
     */
    void showRestricted(Consumer<String> open) {
        if (!usable()) return;
        restrictedPeople(people -> {
            if (restrictedScreen != null) restrictedScreen.dismiss();
            restrictedScreen = new PeopleScreen(activity, palette, avatar, PeopleScreen.Kind.RESTRICTED, person -> {
                if (usable()) flow.start(ChatManageFlow.Command.unrestrictPerson(person.id,
                        person.name.isEmpty() ? "this person" : person.name), null);
            }, person -> {
                if (usable()) open.accept(person.thread);
            });
            restrictedScreen.show(people);
        });
    }

    private void restrictedPeople(Consumer<List<SavedPeople.Person>> done) {
        background(() -> NativeChatManager.restrictedNative(path, account), null, read -> {
            if (read == null) status("Restricted people cannot be read right now.");
            else done.accept(SavedPeople.withChats(read));
        });
    }

    /** Fills {@code column}, above the composer of a restricted person\u2019s chat, with the way back. */
    void restrictedLine(String thread, LinearLayout column, Runnable refresh) {
        load(thread, chat -> {
            String said = ChatManageFlow.restrictedLine(chat);
            if (said == null) return;
            LinearLayout row = new LinearLayout(activity);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(dp(16), 0, dp(8), 0);
            row.addView(text(said, 14, palette.muted), new LinearLayout.LayoutParams(0, -2, 1));
            String label = ChatDetails.label(ChatManageFlow.Option.UNRESTRICT);
            row.addView(action(label, label + " " + chat.who(), palette.link,
                    () -> choose(ChatManageFlow.Option.UNRESTRICT, thread, chat, refresh)),
                    new LinearLayout.LayoutParams(-2, -2));
            column.addView(row, new LinearLayout.LayoutParams(-1, -2));
        });
    }

    /** The account's own link, to copy, share or scan. Made from what is saved; nothing is asked of Messenger. */
    void showOwnLink() {
        if (!usable()) return;
        background(() -> NativeChatManager.ownUsernameNative(path, account), "", username -> {
            String link = OwnLink.link(username, account);
            if (link == null) return;
            LinearLayout column = new LinearLayout(activity);
            column.setOrientation(LinearLayout.VERTICAL);
            column.setPadding(dp(24), dp(8), dp(24), 0);
            ImageView code = InviteLink.code(activity, link, "QR code of your link");
            if (code != null) column.addView(code, new LinearLayout.LayoutParams(-1, -2));
            TextView shown = text(link, 15, palette.ink);
            shown.setTextIsSelectable(true);
            ScreenParts.inCenter(shown);
            shown.setPadding(0, dp(12), 0, dp(4));
            column.addView(shown, new LinearLayout.LayoutParams(-1, -2));
            column.addView(action(OwnLink.COPY, OwnLink.COPY, palette.link, () -> {
                if (InviteLink.copy(activity, link, "Your link")) status(OwnLink.COPIED);
            }), new LinearLayout.LayoutParams(-1, -2));
            column.addView(action(OwnLink.SHARE, OwnLink.SHARE, palette.link, () -> {
                if (!InviteLink.share(activity, link)) status("No app can share this link");
            }), new LinearLayout.LayoutParams(-1, -2));
            android.widget.ScrollView scroll = new android.widget.ScrollView(activity);
            scroll.addView(column);
            dismiss(linkScreen);
            linkScreen = new ChatQuestion(activity).setTitle(OwnLink.TITLE).setView(scroll)
                    .setPositiveButton("Close", null).create();
            linkScreen.show();
        });
    }

    /** Pick a saved person and send their card into this plain chat, after a question naming both. */
    void shareContact(String thread) {
        if (!usable() || !flow.offer()) return;
        background(() -> NativeChatManager.savedPeopleNative(path, account), null, read -> {
            if (read == null) {
                status("Saved people cannot be read right now.");
                return;
            }
            if (cardScreen != null) cardScreen.dismiss();
            cardScreen = new PeopleScreen(activity, palette, avatar, PeopleScreen.Kind.CARD, person -> {
                cardScreen.dismiss();
                // Read again: the chat may have changed while the list was up.
                load(thread, chat -> {
                    if (chat == null || !chat.plain() || chat.held() || chat.blocked) {
                        status(ChatManageFlow.REFUSED);
                        return;
                    }
                    flow.start(ChatManageFlow.Command.shareContact(thread, person.id, person.shown(),
                            chat.shownName().isEmpty() ? "this chat" : chat.shownName()), null);
                });
            }, null);
            cardScreen.show(SavedPeople.parse(read));
        });
    }

    void themes(ThemeScreen list) { catalogue = list; }

    void people(BiConsumer<String, String> open) { openPerson = open; }

    void closeMembers() { dismiss(memberScreen); }

    /** {@code refresh} redraws the open chat, and leaves it once it has been deleted. */
    void choose(ChatManageFlow.Option option, String thread, ChatManageFlow.Chat chat, Runnable refresh) {
        if (!usable()) return;
        changed = refresh;
        switch (option) {
            case MEMBERS:
                showMembers(thread, chat);
                break;
            case RENAME:
                rename(thread, chat.name);
                break;
            case NICKNAMES:
                nicknames(thread, chat);
                break;
            case PHOTO:
                pickPhoto(thread);
                break;
            case APPROVAL:
                approval(thread, chat.approval);
                break;
            case RESET_INVITE:
                resetInvite(thread, chat.invite);
                break;
            case QUICK_EMOJI:
                quickEmoji(thread);
                break;
            case THEME:
                theme(thread);
                break;
            case MUTE:
                mute(thread, chat);
                break;
            default:
                ChatManageFlow.Command command;
                if (option == ChatManageFlow.Option.DELETE && chat.encrypted) {
                    int others = otherDevices();
                    command = ChatManageFlow.Command.deleteSealed(thread, chat.shownName(), tells(others), others,
                            chat.sealedGroup(), !chat.held());
                } else {
                    command = ChatManageFlow.Command.chosen(option, thread, chat);
                }
                if (command != null) flow.start(command, null);
        }
    }

    /** Offers the chat's disappearing setting as saved now; a changed one is asked about once, then sent. */
    void disappearing(String thread, Runnable refresh) {
        if (!usable()) return;
        changed = refresh;
        if (!flow.offer()) return;
        background(() -> NativeExpiry.settingNative(path, account, thread), -1L, setting -> {
            long[] offered = ChatDetails.timers(setting);
            String[] labels = new String[offered.length];
            int found = 0;
            for (int i = 0; i < offered.length; i++) {
                labels[i] = ChatDetails.timer(offered[i]);
                if (offered[i] == setting) found = i;
            }
            int present = found;
            ask(new ChatQuestion(activity).setTitle(ChatDetails.DISAPPEARING)
                    .setSingleChoiceItems(labels, present, (d, index) -> {
                        d.dismiss();
                        if (index != present) flow.start(ChatManageFlow.Command.disappearing(thread,
                                offered[index] < 0 ? 0 : (int) (offered[index] >> 1)), null);
                    }).setNegativeButton("Cancel", null).create());
        });
    }

    /** After this device's mark was set. */
    void markUnread(String thread, ChatManageFlow.Chat chat) {
        if (usable()) flow.markUnread(thread, chat);
    }

    /** Fills {@code column}, under the line saying why a held chat cannot be replied to, with what it allows. */
    void heldActions(String thread, LinearLayout column, Runnable refresh) {
        load(thread, chat -> {
            if (chat == null) return;
            LinearLayout row = new LinearLayout(activity);
            List<ChatManageFlow.Option> options = ChatManageFlow.heldOptions(chat);
            for (ChatManageFlow.Option option : options) {
                String label = ChatDetails.label(option);
                boolean harmful = option == ChatManageFlow.Option.DELETE || option == ChatManageFlow.Option.BLOCK;
                String spoken = option == ChatManageFlow.Option.BLOCK || option == ChatManageFlow.Option.UNBLOCK
                        ? label + " " + chat.who() : label;
                row.addView(action(label, spoken, harmful ? palette.danger : palette.link,
                        () -> choose(option, thread, chat, refresh)), new LinearLayout.LayoutParams(0, -2, 1));
            }
            column.addView(row, new LinearLayout.LayoutParams(-1, -2));
            // Its people are not saved yet, so there is nothing here to name to our other devices.
            if (chat.encrypted && chat.held() && !options.contains(ChatManageFlow.Option.DELETE)) {
                TextView note = text("Delete encrypted chats in Meta's Messenger.", 14, palette.muted);
                ScreenParts.inCenter(note);
                note.setPadding(dp(16), 0, dp(16), dp(12));
                column.addView(note, new LinearLayout.LayoutParams(-1, -2));
            }
        });
    }

    /** Reads the chat again and asks only if the setting is still the one the row showed. */
    private void approval(String thread, Boolean shown) {
        if (!flow.offer()) return;
        load(thread, now -> {
            String stale = ChatManageFlow.staleApproval(now, shown);
            if (stale != null) {
                status(stale);
                if (changed != null) changed.run();
                return;
            }
            flow.start(ChatManageFlow.Command.approval(thread, !shown), null);
        });
    }

    /** Reads the chat again and asks only if the link is still the one the row drew. */
    private void resetInvite(String thread, String shown) {
        if (!flow.offer()) return;
        load(thread, now -> {
            String stale = ChatManageFlow.staleInvite(now, shown);
            if (stale != null) {
                status(stale);
                if (changed != null) changed.run();
                return;
            }
            flow.start(ChatManageFlow.Command.resetInvite(thread), null);
        });
    }

    private void rename(String thread, String current) {
        EditText name = new EditText(activity);
        name.setSingleLine(true);
        name.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        name.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(ChatManageFlow.MAX_NAME) });
        name.setContentDescription("Group name");
        name.setSaveEnabled(false);
        name.setText(current);
        AlertDialog input = new ChatQuestion(activity).setTitle("Group name").setView(name)
                .setPositiveButton("Next", (d, which) -> {
                    String next = name.getText().toString().trim();
                    if (usable() && !next.isEmpty()) flow.start(ChatManageFlow.Command.rename(thread, next), null);
                })
                .setNegativeButton("Cancel", null).create();
        ask(input);
        Button next = input.getButton(AlertDialog.BUTTON_POSITIVE);
        if (next == null) return;
        next.setEnabled(!current.trim().isEmpty());
        name.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable value) {
                next.setEnabled(!value.toString().trim().isEmpty());
            }
        });
    }

    /** A one-to-one has two people to name. */
    private void nicknames(String thread, ChatManageFlow.Chat chat) {
        ChatManageFlow.Member other = chat.member(chat.peer), own = chat.member(account);
        String[] people = { entry(other.name.isEmpty() ? "The other person" : other.name, other),
                entry("You", own) };
        ask(new ChatQuestion(activity).setTitle("Nicknames")
                .setItems(people, (d, index) -> {
                    if (usable()) nickname(thread, index == 0 ? other : own);
                })
                .setNegativeButton("Cancel", null).create());
    }

    private static String entry(String who, ChatManageFlow.Member member) {
        return member.nickname.isEmpty() ? who : who + " · " + member.nickname;
    }

    private String called(ChatManageFlow.Member member) {
        return member.id.equals(account) ? "you" : member.name.isEmpty() ? "this person" : member.name;
    }

    private void nickname(String thread, ChatManageFlow.Member member) {
        EditText name = new EditText(activity);
        name.setSingleLine(true);
        name.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_WORDS);
        name.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(ChatManageFlow.MAX_NICKNAME) });
        name.setContentDescription("Nickname, empty to clear");
        name.setHint(member.name);
        name.setSaveEnabled(false);
        name.setText(member.nickname);
        AlertDialog input = new ChatQuestion(activity).setTitle("Nickname for " + called(member))
                .setView(name)
                .setPositiveButton("Next", (d, which) -> {
                    String next = name.getText().toString().trim();
                    if (usable() && !next.equals(member.nickname)) flow.start(
                            ChatManageFlow.Command.nickname(thread, member.id, next, called(member)), null);
                })
                .setNegativeButton("Cancel", null).create();
        ask(input);
    }

    private void quickEmoji(String thread) {
        if (!flow.offer()) return;
        ask(EmojiPicker.build(activity,
                activity.getSharedPreferences(EmojiPicker.storeName(account), Context.MODE_PRIVATE), false, symbol -> {
                    if (usable() && EmojiText.shortcut(symbol))
                        flow.start(ChatManageFlow.Command.quickEmoji(thread, symbol), null);
                }));
    }

    /** The server's theme list, or without one the themes seen in saved chats. */
    private void theme(String thread) {
        if (!flow.offer()) return;
        if (catalogue == null) {
            seenThemes(thread);
            return;
        }
        catalogue.list(names -> {
            if (!usable()) return;
            if (names.isEmpty()) {
                seenThemes(thread);
                return;
            }
            List<Long> ids = new ArrayList<>(names.keySet());
            CharSequence[] entries = new CharSequence[ids.size()];
            for (int i = 0; i < entries.length; i++) entries[i] = catalogue.row(ids.get(i), names.get(ids.get(i)));
            ask(new ChatQuestion(activity).setTitle("Theme for everyone")
                    .setItems(entries, (d, index) -> {
                        if (usable()) flow.start(
                                ChatManageFlow.Command.theme(thread, Long.toString(ids.get(index))), null);
                    })
                    .setNegativeButton("Cancel", null).create());
        });
    }

    /** Only themes already seen in saved chats, and the default, each shown by its color. */
    private void seenThemes(String thread) {
        background(() -> NativeChatManager.themesNative(path, account), null, themes -> {
            if (themes == null || themes.length < 2) {
                status("Themes cannot be read right now.");
                return;
            }
            CharSequence[] entries = new CharSequence[themes.length / 2];
            for (int i = 0; i < entries.length; i++) {
                int color = Integer.parseInt(themes[i * 2 + 1]);
                String label = "●  " + (i == 0 ? "Default blue" : String.format("Color #%06X", color & 0xFFFFFF));
                SpannableString entry = new SpannableString(label);
                entry.setSpan(new ForegroundColorSpan(color), 0, 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                entries[i] = entry;
            }
            ask(new ChatQuestion(activity).setTitle("Theme for everyone (seen in your chats)")
                    .setItems(entries, (d, index) -> {
                        if (usable()) flow.start(ChatManageFlow.Command.theme(thread, themes[index * 2]), null);
                    })
                    .setNegativeButton("Cancel", null).create());
        });
    }

    private void pickPhoto(String thread) {
        if (!flow.offer()) return;
        photoThread = thread;
        Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("image/*");
        try {
            activity.startActivityForResult(pick, PICK_PHOTO);
        } catch (RuntimeException unavailable) {
            photoThread = null;
            status("No file picker available");
        }
    }

    /** The picker's answer. The picture is cropped here and uploaded only after the question is answered. */
    void photoPicked(int result, Intent data) {
        String thread = photoThread;
        photoThread = null;
        Uri picked = result == Activity.RESULT_OK && data != null ? data.getData() : null;
        if (thread == null || picked == null || !"content".equals(picked.getScheme()) || !usable()) return;
        background(() -> {
            byte[] raw = null;
            try (InputStream in = activity.getContentResolver().openInputStream(picked)) {
                if (in == null) return null;
                raw = AttachmentInput.read(in, -1);
                return GroupPhoto.prepare(raw);
            } catch (OutOfMemoryError exhausted) {
                return null;
            } finally {
                if (raw != null) Arrays.fill(raw, (byte) 0);
            }
        }, null, jpeg -> {
            if (jpeg == null) status("Choose a readable picture up to 8 MB");
            else flow.start(ChatManageFlow.Command.photo(thread, jpeg), null);
        });
    }

    /** A confirmed change for everyone must show, so this device's own choice for the chat is dropped. */
    private void dropOwnQuickEmoji(String thread) {
        activity.getSharedPreferences("quick-emoji-" + account, Context.MODE_PRIVATE)
                .edit().remove(ChatMedia.avatarKey(thread)).apply();
    }

    private void mute(String thread, ChatManageFlow.Chat chat) {
        List<String> labels = new ArrayList<>();
        List<Long> durations = new ArrayList<>();
        if (chat.mutedAt(System.currentTimeMillis())) {
            labels.add("Turn notifications back on");
            durations.add(0L);
        }
        for (int i = 0; i < ChatAlerts.DURATIONS.length; i++) {
            labels.add(ChatAlerts.LABELS[i]);
            durations.add(ChatAlerts.DURATIONS[i]);
        }
        ask(new ChatQuestion(activity).setTitle("Mute on your account, on all devices")
                .setItems(labels.toArray(new String[0]), (d, index) -> {
                    if (!usable()) return;
                    long duration = durations.get(index);
                    long until = duration == 0 ? ChatManageFlow.MUTE_OFF
                            : duration == ChatAlerts.ALWAYS ? ChatManageFlow.MUTE_UNTIL_OFF
                            : ChatAlerts.until(System.currentTimeMillis(), duration);
                    flow.start(ChatManageFlow.Command.mute(thread, until), null);
                })
                .setNegativeButton("Cancel", null).create());
    }

    private int dp(int n) { return Math.round(activity.getResources().getDisplayMetrics().density * n); }

    private TextView text(String value, int size, int color) {
        TextView view = new TextView(activity);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return ScreenParts.fromStart(view);
    }

    private TextView action(String label, String spoken, int color, Runnable run) {
        TextView view = new TextView(activity) {
            @Override public CharSequence getAccessibilityClassName() { return "android.widget.Button"; }
        };
        view.setText(label);
        view.setTextSize(15);
        view.setTextColor(color);
        view.setGravity(Gravity.CENTER);
        view.setMinWidth(dp(48));
        view.setMinHeight(dp(48));
        view.setPadding(dp(12), 0, dp(12), 0);
        view.setContentDescription(spoken);
        view.setFocusable(true);
        view.setOnClickListener(v -> { if (usable()) run.run(); });
        return view;
    }

    private String shown(ChatManageFlow.Member member) {
        if (!member.nickname.isEmpty()) return member.nickname;
        return member.id.equals(account) ? "You" : member.name.isEmpty() ? "Name not saved yet" : member.name;
    }

    private void showMembers(String thread, ChatManageFlow.Chat chat) {
        dismiss(memberScreen);
        memberThread = thread;
        memberPlain = chat.plain();
        memberNicknames = chat.plain() || chat.offers(ChatManageFlow.NICKNAME);
        memberRuns = chat.runsGroup();
        members.clear();
        members.addAll(chat.members);
        Dialog screen = new Dialog(activity, palette.dark ? android.R.style.Theme_Material_NoActionBar
                : android.R.style.Theme_Material_Light_NoActionBar);
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setBackgroundColor(palette.background);
        LinearLayout header = new LinearLayout(activity);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.addView(action("✕", "Close members", palette.link, screen::dismiss),
                new LinearLayout.LayoutParams(dp(56), dp(56)));
        TextView title = text("Members", 21, palette.ink);
        title.setTypeface(Typeface.create("sans-serif", Typeface.BOLD));
        header.addView(title, new LinearLayout.LayoutParams(0, -2, 1));
        header.addView(action("Add people", "Add people to this group", palette.link, () -> addPeople(thread)));
        column.addView(header);

        memberAdapter = new BaseAdapter() {
            @Override public int getCount() { return members.size(); }
            @Override public Object getItem(int i) { return members.get(i); }
            @Override public long getItemId(int i) { return i; }
            @Override public boolean areAllItemsEnabled() { return false; }
            @Override public boolean isEnabled(int i) { return false; }
            @Override public View getView(int i, View recycled, ViewGroup parent) {
                return memberRow(members.get(i), recycled);
            }
        };
        ListView list = new ListView(activity);
        list.setDivider(new ColorDrawable(palette.divider));
        list.setDividerHeight(1);
        list.setAdapter(memberAdapter);
        column.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));
        screen.setContentView(column);
        Window window = screen.getWindow();
        FullScreen.apply(window, palette);
        FullScreen.slides(window);
        memberScreen = screen;
        screen.show();
        window.setLayout(-1, -1);
    }

    private View memberRow(ChatManageFlow.Member member, View recycled) {
        LinearLayout row = recycled instanceof LinearLayout ? (LinearLayout) recycled : null;
        if (row == null) {
            row = new LinearLayout(activity);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(dp(16), dp(4), dp(8), dp(4));
            row.setMinimumHeight(dp(56));
            TextView circle = text("", 15, palette.ink);
            circle.setGravity(Gravity.CENTER);
            circle.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            circle.setOutlineProvider(new ViewOutlineProvider() {
                @Override public void getOutline(View view, Outline outline) {
                    outline.setOval(0, 0, view.getWidth(), view.getHeight());
                }
            });
            circle.setClipToOutline(true);
            row.addView(circle, new LinearLayout.LayoutParams(dp(40), dp(40)));
            LinearLayout names = new LinearLayout(activity);
            names.setOrientation(LinearLayout.VERTICAL);
            names.setPaddingRelative(dp(12), 0, 0, 0);
            for (int size : new int[]{ 16, 13 }) {
                TextView line = text("", size, size == 16 ? palette.ink : palette.muted);
                line.setSingleLine(true);
                line.setEllipsize(TextUtils.TruncateAt.END);
                names.addView(line, new LinearLayout.LayoutParams(-1, -2));
            }
            row.addView(names, new LinearLayout.LayoutParams(0, -2, 1));
            row.addView(action("Nickname", "Nickname", palette.link, () -> {}));
            row.addView(action("Remove", "Remove", palette.danger, () -> {}));
            row.addView(action("\u22EE", "Admin options", palette.link, () -> {}),
                    new LinearLayout.LayoutParams(dp(48), dp(48)));
        }
        TextView circle = (TextView) row.getChildAt(0);
        InitialDrawable.fill(circle, member.id, member.shown());
        avatar.accept(circle, member.id);
        LinearLayout names = (LinearLayout) row.getChildAt(1);
        ((TextView) names.getChildAt(0)).setText(shown(member));
        // The real name stays readable under a nickname, and who runs a plain group is said there.
        TextView real = (TextView) names.getChildAt(1);
        String under = ChatManageFlow.underName(member, account, memberPlain);
        real.setText(under);
        real.setVisibility(under.isEmpty() ? View.GONE : View.VISIBLE);
        View nickname = row.getChildAt(2);
        nickname.setVisibility(memberNicknames ? View.VISIBLE : View.GONE);
        nickname.setContentDescription("Nickname for " + shown(member));
        // The picture and names open that person's page; the account's own have none.
        boolean someone = openPerson != null && !member.id.equals(account) && PersonPage.account(member.id);
        View.OnClickListener open = !someone ? null : v -> {
            if (usable()) openPerson.accept(member.id, member.shown());
        };
        names.setOnClickListener(open);
        names.setClickable(someone);
        names.setContentDescription(!someone ? null : "Profile of " + shown(member)
                + (under.isEmpty() ? "" : ". " + under));
        circle.setOnClickListener(open);
        circle.setClickable(someone);
        String chat = memberThread;
        nickname.setOnClickListener(v -> { if (usable()) nickname(chat, member); });
        View remove = row.getChildAt(3);
        remove.setVisibility(member.id.equals(account) ? View.GONE : View.VISIBLE);
        remove.setContentDescription("Remove " + shown(member));
        String thread = memberThread;
        remove.setOnClickListener(v -> {
            if (usable()) flow.start(ChatManageFlow.Command.remove(thread, member.id, asked(member)), null);
        });
        View role = row.getChildAt(4);
        role.setVisibility(memberRuns && !member.id.equals(account) ? View.VISIBLE : View.GONE);
        role.setContentDescription("Admin options for " + shown(member));
        role.setOnClickListener(v -> { if (usable()) role(thread, member); });
        return row;
    }

    private static String asked(ChatManageFlow.Member member) {
        return member.shown().isEmpty() ? "this person" : member.shown();
    }

    /** The one change of role a member can have, offered only from a list that still matches what is saved. */
    private void role(String thread, ChatManageFlow.Member member) {
        load(thread, now -> {
            String stale = ChatManageFlow.staleRole(now, member.id, member.admin);
            if (stale != null) {
                status(stale);
                reloadMembers(thread);
                return;
            }
            boolean make = !member.admin;
            ask(new ChatQuestion(activity)
                    .setTitle(shown(member))
                    .setItems(new CharSequence[]{ make ? "Make admin" : "Remove admin" }, (d, which) -> {
                        if (usable()) flow.start(ChatManageFlow.Command.admin(thread, member.id, asked(member), make),
                                null);
                    })
                    .setNegativeButton("Cancel", null).create());
        });
    }

    private void reloadMembers(String thread) {
        if (memberScreen == null || !memberScreen.isShowing() || !thread.equals(memberThread)) return;
        load(thread, chat -> {
            if (chat == null || !chat.inGroup() && !chat.sealedGroup()) {
                dismiss(memberScreen);
                return;
            }
            memberRuns = chat.runsGroup();
            members.clear();
            members.addAll(chat.members);
            memberAdapter.notifyDataSetChanged();
        });
    }

    private void addPeople(String thread) {
        Set<String> excluded = new HashSet<>();
        excluded.add(account);
        for (ChatManageFlow.Member member : members) excluded.add(member.id);
        dismiss(picker);
        picker = NewMessage.pick(activity, account, new NewMessage.Pick("Add people", "Add", 1, excluded,
                (people, close) -> {
                    List<String> ids = new ArrayList<>();
                    for (NewMessageFlow.Person person : people) ids.add(person.userId);
                    flow.start(ChatManageFlow.Command.add(thread, ids), close);
                }), savedAvatar);
    }

    void newGroup(Consumer<String> open) { newGroup(open, null, null); }

    /** With {@code with} not null, that person is already picked. */
    void newGroup(Consumer<String> open, String with, String name) {
        if (!usable()) return;
        openGroup = open;
        Set<String> excluded = new HashSet<>();
        excluded.add(account);
        dismiss(picker);
        picker = NewMessage.pick(activity, account, new NewMessage.Pick("New group", "Create group", 2, excluded,
                (people, close) -> {
                    List<String> ids = new ArrayList<>(), names = new ArrayList<>();
                    for (NewMessageFlow.Person person : people) {
                        ids.add(person.userId);
                        names.add(person.name);
                    }
                    flow.start(ChatManageFlow.Command.create(ids, names), close);
                }, with == null || account.equals(with) ? null
                        : new NewMessageFlow.Person(with, name, "", null, NativeInboxAdapter.PERSON + with)),
                savedAvatar);
    }

    // ChatManageFlow.Screen

    @Override public void confirm(ChatManageFlow.Command command, Runnable yes, Runnable no) {
        if (!usable()) {
            no.run();
            return;
        }
        AlertDialog.Builder builder = new ChatQuestion(activity)
                .setTitle(command.title)
                .setMessage(command.message)
                .setPositiveButton(command.button, (d, which) -> yes.run())
                .setNegativeButton("Cancel", null);
        if (command.photo != null) {
            Bitmap picture = BitmapFactory.decodeByteArray(command.photo, 0, command.photo.length);
            if (picture == null) {
                no.run();
                status("Couldn’t show this picture");
                return;
            }
            ImageView preview = new ImageView(activity);
            preview.setImageBitmap(picture);
            preview.setContentDescription("The new group photo");
            preview.setAdjustViewBounds(true);
            preview.setMaxHeight(dp(240));
            builder.setView(preview);
        }
        AlertDialog next = builder.create();
        next.setOnDismissListener(d -> no.run());
        ask(next);
    }

    @Override public void status(String text) {
        if (usable()) Toast.makeText(activity, text, Toast.LENGTH_LONG).show();
    }

    @Override public void finished(ChatManageFlow.Command command, ChatManageFlow.Outcome outcome, String opened) {
        if (!usable()) return;
        boolean done = outcome == ChatManageFlow.Outcome.DONE;
        if (command.action == ChatManageFlow.REMOVE_LOCAL || command.action == ChatManageFlow.DELETE_SEALED) {
            status(ChatManageFlow.sealedText(command, outcome));
            return;
        }
        if (command.action == ChatManageFlow.REMOVE_MESSAGE) {
            if (done) {
                status("Removed for you");
            } else {
                status(outcome == ChatManageFlow.Outcome.UNKNOWN ? "Removal wasn’t confirmed. Check the chat."
                        : "Couldn’t remove this message.");
            }
            return;
        }
        if (command.action == ChatManageFlow.MARK_UNREAD) {
            // The chat is marked here either way, so a line is enough.
            status(done ? ChatManageFlow.UNREAD_DONE : outcome == ChatManageFlow.Outcome.FAILED
                    ? ChatManageFlow.UNREAD_REFUSED : ChatManageFlow.UNREAD_UNKNOWN);
            return;
        }
        if (done) {
            String restriction = ChatManageFlow.restrictionDone(command);
            status(restriction != null ? restriction : command.action == ChatManageFlow.SHARE_CONTACT ? ChatManageFlow.CONTACT_SENT
                    : command.action == ChatManageFlow.RESET_INVITE ? ChatManageFlow.INVITE_RESET
                    : command.action == ChatManageFlow.ARCHIVE ? ChatManageFlow.ARCHIVED
                    : command.action == ChatManageFlow.UNARCHIVE ? ChatManageFlow.UNARCHIVED : ChatManageFlow.DONE);
        } else {
            String failed = command.action == ChatManageFlow.PIN ? "Can’t pin message"
                    : command.action == ChatManageFlow.SHARE_CONTACT ? "Not sent" : "Not changed";
            ask(new ChatQuestion(activity)
                    .setTitle(outcome == ChatManageFlow.Outcome.FAILED ? failed
                            : outcome == ChatManageFlow.Outcome.PARTIAL ? ChatManageFlow.PARTIAL_TITLE
                            : outcome == ChatManageFlow.Outcome.GONE ? ChatManageFlow.GONE_TITLE
                            : "Not confirmed")
                    .setMessage(ChatManageFlow.text(command, outcome))
                    .setPositiveButton("OK", null).create());
        }
        if (done && command.action == ChatManageFlow.CREATE) {
            if (opened != null && openGroup != null) openGroup.accept(opened);
            else status("The group will appear in Chats.");
            return;
        }
        if (done && command.action == ChatManageFlow.QUICK_EMOJI) dropOwnQuickEmoji(command.thread);
        if (done && command.action == ChatManageFlow.MUTE && command.muteUntil != ChatManageFlow.MUTE_OFF)
            MessageNotifier.cancelMessages(activity, command.thread);
        if (done && command.action == ChatManageFlow.DELETE) {
            deleted.add(command.thread);
            MessageNotifier.cancelThread(activity, command.thread);
        }
        if (done && (command.action == ChatManageFlow.DELETE || command.action == ChatManageFlow.LEAVE
                || command.action == ChatManageFlow.ARCHIVE || command.action == ChatManageFlow.BLOCK
                || command.action == ChatManageFlow.RESTRICT))
            ChatShortcuts.drop(activity, account, command.thread);
        // Its notices go at once; a later refresh would take them down too.
        if (done && command.action == ChatManageFlow.RESTRICT)
            MessageNotifier.cancelThread(activity, command.thread);
        if (command.action == ChatManageFlow.UNRESTRICT_PERSON && restrictedScreen != null
                && restrictedScreen.showing()) restrictedPeople(restrictedScreen::update);
        if (command.action == ChatManageFlow.UNBLOCK_PERSON && blockedScreen != null && blockedScreen.showing()) {
            // Someone just unblocked is no longer on Messenger's list either.
            if (done && command.ids.length == 1) messengerBlocked = SavedPeople.withoutPerson(messengerBlocked, command.ids[0]);
            refreshBlocked(blockedScreen);
        }
        reloadMembers(command.thread);
        if (done && changed != null) changed.run();
    }

    // ChatManageFlow.Port

    private long handle() {
        MessengerSyncState.Snapshot now = MessengerSyncState.get();
        return !MessengerSyncState.signingOut && account.equals(now.account) ? now.handle : 0;
    }

    @Override public boolean online() {
        return handle() != 0 && MessengerSyncState.get().canSend(NativeSendFlow.Kind.PLAIN);
    }

    @Override public boolean sendingAllowed() {
        if (port != this) return port.sendingAllowed();
        return NativeSendSetting.allowed(NativeSendSetting.of(activity.getSharedPreferences(
                MessengerSyncService.PREFERENCES, Context.MODE_PRIVATE)), account);
    }

    @Override public void request(ChatManageFlow.Command command, LongConsumer done) {
        long session = handle();
        requestedOn = session;
        boolean timer = command.action == ChatManageFlow.DISAPPEARING;
        requestedSend = timer || command.action == ChatManageFlow.REMOVE_MESSAGE;
        if (session == 0) {
            done.accept(0);
            return;
        }
        if (requestedSend) {
            background(() -> handle() != session || !sendingAllowed() ? 0L
                    : timer ? NativeWebSession.sendE2eeTimerNative(session, command.thread, Integer.parseInt(command.name))
                    : NativeWebSession.removeNative(session, command.thread, command.ids[0]), 0L, done::accept);
            return;
        }
        background(() -> {
            if (command.photo == null) return NativeChatManager.requestNative(session, command.action,
                    command.thread, command.name, command.ids, command.muteUntil);
            // Another account or a sign-out since the question uploads nothing.
            try {
                return handle() == session && sendingAllowed()
                        ? NativeChatManager.photoNative(session, command.thread, command.photo) : 0L;
            } finally {
                Arrays.fill(command.photo, (byte) 0);
            }
        }, 0L, done::accept);
    }

    @Override public void removeSealed(ChatManageFlow.Command command, LongConsumer done) {
        long session = handle();
        requestedOn = session;
        requestedSend = true;
        background(() -> {
            if (MessengerSyncState.signingOut || handle() != session) return 0L;
            long result = command.action == ChatManageFlow.DELETE_SEALED
                    ? NativeWebSession.deleteSealedNative(session, path, account, command.thread, command.tells())
                    : NativeWebSession.removeSealedNative(session, path, account, command.thread, command.ids[0],
                            command.tells());
            if (result != 0) NativeInbox.Changes.publish(path, account);
            return result;
        }, 0L, done::accept);
    }

    @Override public void removedHere(ChatManageFlow.Command command) {
        if (!usable() || command.action != ChatManageFlow.DELETE_SEALED) return;
        deleted.add(command.thread);
        MessageNotifier.cancelThread(activity, command.thread);
        ChatShortcuts.drop(activity, account, command.thread);
        reloadMembers(command.thread);
        if (changed != null) changed.run();
    }

    /** Request numbers restart with each session, so a state is only read from the one that was asked. */
    @Override public String state(long request) {
        if (requestedOn == 0 || handle() != requestedOn) return "absent";
        if (requestedSend) {
            MessengerSyncState.Snapshot now = MessengerSyncState.get();
            if (now.handle != requestedOn || !account.equals(now.account)) return "absent";
            return ChatManageFlow.removalState(NativeSendStatus.find(now.status, request));
        }
        try { return NativeChatManager.stateNative(requestedOn, request); }
        catch (RuntimeException | LinkageError unavailable) { return "absent"; }
    }

    @Override public String created(long request) {
        if (requestedOn == 0 || handle() != requestedOn) return null;
        try { return NativeChatManager.createdNative(requestedOn, request); }
        catch (RuntimeException | LinkageError unavailable) { return null; }
    }

    @Override public void saved(String thread, Consumer<Boolean> done) {
        background(() -> NativeChatManager.infoNative(path, account, thread) != null, false, done);
    }
}
