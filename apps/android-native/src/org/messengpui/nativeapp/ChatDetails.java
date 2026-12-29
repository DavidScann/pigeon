package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * Which buttons and rows one chat's details screen and short list menu have, in what order and under
 * which labels. No Android types, so a host test can drive it. What a chat may be offered comes from
 * {@link ChatManageFlow#options}; this only places it, beside the choices kept on this device.
 *
 * <p>Implementation choice: the grouping and order are not taken from a capture of Messenger. Labels
 * are Messenger's own where one fits.
 */
final class ChatDetails {
    /** Where a button or row sits. A choice shown after a tap keeps its row's ID. */
    enum Id {
        AUDIO_CALL, VIDEO_CALL, MUTE, SEARCH, THEME, QUICK_REACTION, NICKNAMES, MEMBERS, NAME, PHOTO, POLL,
        MEDIA, PINNED, PIN, ACCEPT, MESSENGER, BLOCK, ARCHIVE, DELETE, LEAVE, DETAILS, MARK, GROUP, READ_RECEIPTS, MENTIONS, BUBBLE,
        PERSON, INVITE_COPY, INVITE_SHARE, INVITE_QR, INVITE_RESET, APPROVAL, RESTRICT, KEYS, DISAPPEARING
    }

    /**
     * What a tap does. Only {@link #MANAGE} changes anything on Messenger, and {@link #MARK_READ} may
     * report messages seen as opening the chat does; every other choice stays on the device.
     */
    enum Action {
        AUDIO_CALL, VIDEO_CALL, SEARCH, MEDIA, PINNED, POLL, MESSENGER, DETAILS,
        DEVICE_MUTE, THEME, DEVICE_EMOJI, MARK_READ, MARK_UNREAD, NEW_GROUP, MANAGE, DEVICE_RECEIPTS, DEVICE_MENTIONS,
        PERSON, COPY_LINK, SHARE_LINK, QR_CODE, PIN_CHAT, UNPIN_CHAT, KEYS, DISAPPEARING, BUBBLE
    }

    static final String COPY_INVITE = "Copy invite link", SHARE_INVITE = "Share link", QR = "QR code",
            COPIED = "Invite link copied", APPROVAL = "Admin approval", RESET_LINK = "Reset link";
    static final String APPROVAL_ON = "New people need to be approved by group admins listed under Members.";
    static final String DISAPPEARING_ON = "Disappearing messages are on for this chat.";

    static final String PROFILE = "Profile";
    static final String CUSTOMIZATION = "Customization", CHAT_INFO = "Chat info", SUPPORT = "Privacy & support";
    /** What TalkBack reads for the search button, whose own label is short to fit large text. */
    static final String SEARCH_SPOKEN = "Search in conversation";
    static final String THIS_DEVICE = "This device only";
    static final String MARK_READ = "Mark as read", MARK_UNREAD = "Mark as unread on this device only";
    /** The same press where it can also reach the account: with sending on, and nobody restricted. */
    static final String MARK_UNREAD_ACCOUNT = "Mark as unread";

    static final String PIN = "Pin", UNPIN = "Unpin", PINNED = "Pinned";

    /** Messenger's own words for it. */
    static final String BUBBLE = "Show as bubble";

    static final String DISAPPEARING = "Disappearing messages";

    /** A chat whose disappearing setting can be changed: encrypted, with one person or with ourselves. */
    static boolean timed(ChatManageFlow.Chat chat) {
        return chat != null && chat.encrypted && chat.kind == 15 && !chat.held() && !chat.blocked;
    }

    /** How a setting reads, from {@code NativeExpiry.settingNative}'s number. */
    static String timer(long setting) {
        if (setting < 0 || setting >> 1 == 0) return "Off";
        return (setting & 1) != 0 ? "After being seen" : ExpiryRules.length(setting >> 1);
    }

    /** What the row offers, in the same numbers: off (-1), 24 hours, and the present one if it is another. */
    static long[] timers(long present) {
        long day = 86_400L << 1;
        return present < 0 || present == day ? new long[] {-1, day} : new long[] {-1, day, present};
    }

    static final String RECEIPTS = "Read receipts", OFF_IN_SETTINGS = "Off in Settings";
    static final String OFF_RESTRICTED = "Off while restricted";
    static final String MENTIONS = "Mentions and replies", MENTIONS_NOTE = "Notify while muted · " + THIS_DEVICE;

    /** The choices this device keeps about one chat that the chat itself does not say. */
    static final class Local {
        /** Whether this chat's read receipts are turned off, or null when that cannot be read. */
        final Boolean receiptsOff;
        /** The account's switches, "Allow sending" and "Typing and read receipts". */
        final boolean sending, sharing;
        /** Whether this chat, muted, still tells of mentions and replies. */
        final boolean mentions;
        /** Whether this chat is pinned, or null when that cannot be read, which offers neither. */
        final Boolean pinned;
        /** The account's chat with itself, where nobody can be called. */
        boolean itself;
        /** The chat's disappearing setting as {@link #timer} reads it, or null to leave its row out. */
        final Long timer;

        Local(Boolean receiptsOff, boolean sending, boolean sharing, boolean mentions) {
            this(receiptsOff, sending, sharing, mentions, null);
        }

        Local(Boolean receiptsOff, boolean sending, boolean sharing, boolean mentions, Boolean pinned) {
            this(receiptsOff, sending, sharing, mentions, pinned, null);
        }

        Local(Boolean receiptsOff, boolean sending, boolean sharing, boolean mentions, Boolean pinned, Long timer) {
            this.timer = timer;
            this.pinned = pinned;
            this.receiptsOff = receiptsOff;
            this.sending = sending;
            this.sharing = sharing;
            this.mentions = mentions;
        }
    }

    /**
     * Whether the account lets a read receipt leave at all. A plain chat's goes with "Allow sending";
     * an encrypted one needs "Typing and read receipts" too.
     */
    static boolean accountReceipts(boolean encrypted, boolean sending, boolean sharing) {
        return sending && (!encrypted || sharing);
    }

    static final class Item {
        final Id id;
        final String label;
        /** A second line saying whom a row affects, or empty. */
        final String note;
        /** Shown in the danger color. */
        final boolean danger;
        /** Null when the tap offers {@link #choices} first. */
        final Action action;
        /** The account-wide option of {@link Action#MANAGE}, else null. */
        final ChatManageFlow.Option option;
        final List<Item> choices;
        /** How a row drawn as a switch stands, or null for any other row. */
        final Boolean checked;
        /** False for a switch that something else holds off. */
        final boolean enabled;

        private Item(Id id, String label, String note, boolean danger, Action action,
                ChatManageFlow.Option option, List<Item> choices) {
            this(id, label, note, danger, action, option, choices, null, true);
        }

        private Item(Id id, String label, String note, boolean danger, Action action,
                ChatManageFlow.Option option, List<Item> choices, Boolean checked, boolean enabled) {
            this.id = id;
            this.label = label;
            this.note = note;
            this.danger = danger;
            this.action = action;
            this.option = option;
            this.choices = choices;
            this.checked = checked;
            this.enabled = enabled;
        }

        private static Item toggle(Id id, String label, String note, Action action, boolean checked,
                boolean enabled) {
            return new Item(id, label, note, false, action, null, Collections.<Item>emptyList(), checked, enabled);
        }

        private static Item manageToggle(Id id, String label, ChatManageFlow.Option option, boolean checked) {
            return new Item(id, label, "", false, Action.MANAGE, option, Collections.<Item>emptyList(), checked, true);
        }

        private static Item of(Id id, String label, Action action) {
            return new Item(id, label, "", false, action, null, Collections.<Item>emptyList());
        }

        private static Item manage(Id id, String label, ChatManageFlow.Option option, boolean danger) {
            return new Item(id, label, "", danger, Action.MANAGE, option, Collections.<Item>emptyList());
        }

        /** One row for a setting. With one version it acts at once; with two it offers both after the tap. */
        private static Item setting(Id id, String label, String note, List<Item> versions) {
            if (versions.size() == 1) {
                Item only = versions.get(0);
                return new Item(id, label, note, false, only.action, only.option, Collections.<Item>emptyList());
            }
            return new Item(id, label, note, false, null, null, Collections.unmodifiableList(versions));
        }
    }

    static final class Section {
        final String heading;
        final List<Item> rows;

        private Section(String heading, List<Item> rows) {
            this.heading = heading;
            this.rows = rows;
        }
    }

    /** The encryption or member line under the name; empty when the chat cannot be read. */
    final String line;
    /** Says what is muted and where, or empty. */
    final String muted;
    /** What Messenger says about this chat that a person should know, one sentence each. */
    final List<String> notices;
    final List<Item> buttons;
    final List<Section> sections;

    private ChatDetails(String line, String muted, List<String> notices, List<Item> buttons,
            List<Section> sections) {
        this.notices = notices;
        this.line = line;
        this.muted = muted;
        this.buttons = buttons;
        this.sections = sections;
    }

    /**
     * @param chat the saved chat, or null when it cannot be read, which leaves only this device's choices
     * @param deviceMuted whether message notifications are muted on this device
     * @param emoji this chat's quick reaction as shown now
     */
    static ChatDetails of(ChatManageFlow.Chat chat, boolean deviceMuted, String emoji, long now) {
        return of(chat, deviceMuted, emoji, now, null);
    }

    static ChatDetails of(ChatManageFlow.Chat chat, boolean deviceMuted, String emoji, long now, Local local) {
        List<ChatManageFlow.Option> options = ChatManageFlow.options(chat);
        boolean accountMute = options.contains(ChatManageFlow.Option.MUTE) && chat.mutedAt(now);

        List<Item> buttons = new ArrayList<>();
        boolean itself = local != null && local.itself;
        if (!itself) {
            buttons.add(Item.of(Id.AUDIO_CALL, "Audio call", Action.AUDIO_CALL));
            buttons.add(Item.of(Id.VIDEO_CALL, "Video call", Action.VIDEO_CALL));
        }
        buttons.add(mute(chat, options, deviceMuted, accountMute));
        buttons.add(Item.of(Id.SEARCH, "Search", Action.SEARCH));

        List<Item> customization = new ArrayList<>();
        // Whom a theme is for is chosen along with it.
        customization.add(Item.of(Id.THEME, "Theme", Action.THEME));
        customization.add(versions(Id.QUICK_REACTION, "Quick reaction", emoji + " · ",
                Item.of(Id.QUICK_REACTION, "Quick reaction on this device only", Action.DEVICE_EMOJI),
                options.contains(ChatManageFlow.Option.QUICK_EMOJI) ? Item.manage(Id.QUICK_REACTION,
                        "Quick reaction for everyone in the chat", ChatManageFlow.Option.QUICK_EMOJI, false) : null));
        if (options.contains(ChatManageFlow.Option.NICKNAMES))
            customization.add(Item.manage(Id.NICKNAMES, "Nicknames", ChatManageFlow.Option.NICKNAMES, false));

        List<Item> info = new ArrayList<>();
        // The other person of a one-to-one. A held chat's sender is not offered a page.
        if (chat != null && chat.known() && (chat.kind == 1 || chat.kind == 15) && PersonPage.account(chat.peer)
                && !chat.held()) {
            info.add(Item.of(Id.PERSON, PROFILE, Action.PERSON));
        }
        Item group = group(chat);
        if (group != null) info.add(group);
        if (options.contains(ChatManageFlow.Option.MEMBERS))
            info.add(Item.manage(Id.MEMBERS, "Members", ChatManageFlow.Option.MEMBERS, false));
        if (options.contains(ChatManageFlow.Option.RENAME))
            info.add(Item.manage(Id.NAME, "Edit group name", ChatManageFlow.Option.RENAME, false));
        if (options.contains(ChatManageFlow.Option.PHOTO))
            info.add(Item.manage(Id.PHOTO, "Change group photo", ChatManageFlow.Option.PHOTO, false));
        if (chat != null && chat.inGroup() && !chat.held()) info.add(Item.of(Id.POLL, "Create poll", Action.POLL));
        if (options.contains(ChatManageFlow.Option.APPROVAL))
            info.add(Item.manageToggle(Id.APPROVAL, APPROVAL, ChatManageFlow.Option.APPROVAL,
                    Boolean.TRUE.equals(chat.approval)));
        // Only Messenger's own link, and only while it says the link is on. Nothing here makes one.
        if (chat != null && chat.inGroup() && !chat.held() && !chat.invite.isEmpty()) {
            Item copy = new Item(Id.INVITE_COPY, COPY_INVITE, chat.invite, false, Action.COPY_LINK, null,
                    Collections.<Item>emptyList());
            info.add(copy);
            info.add(Item.of(Id.INVITE_SHARE, SHARE_INVITE, Action.SHARE_LINK));
            info.add(Item.of(Id.INVITE_QR, QR, Action.QR_CODE));
            // For an admin, like the other admin rows: with sending off a tap asks to turn it on; else it asks first.
            if (options.contains(ChatManageFlow.Option.RESET_INVITE))
                info.add(Item.manage(Id.INVITE_RESET, RESET_LINK, ChatManageFlow.Option.RESET_INVITE, false));
        }
        info.add(Item.of(Id.MEDIA, "View media, files & links", Action.MEDIA));
        if (chat != null && chat.known() && !chat.held())
            info.add(Item.of(Id.PINNED, "Pinned messages", Action.PINNED));

        List<Item> support = new ArrayList<>();
        if (chat != null && chat.encrypted && chat.known() && !chat.held()) support.add(new Item(Id.KEYS,
                CompareKeys.ENTRY, CompareKeys.ENTRY_NOTE, false, Action.KEYS, null, Collections.<Item>emptyList()));
        // Only a group has messages meant for one of several people.
        if (local != null && chat != null && (chat.inGroup() || chat.sealedGroup()) && !chat.held())
            support.add(Item.toggle(Id.MENTIONS, MENTIONS, MENTIONS_NOTE, Action.DEVICE_MENTIONS, local.mentions, true));
        Item receipts = receipts(chat, local);
        if (receipts != null) support.add(receipts);
        if (local != null && local.timer != null && timed(chat))
            support.add(new Item(Id.DISAPPEARING, DISAPPEARING, timer(local.timer), false, Action.DISAPPEARING, null,
                    Collections.<Item>emptyList()));
        if (options.contains(ChatManageFlow.Option.ACCEPT))
            support.add(manage(ChatManageFlow.Option.ACCEPT));
        if (!itself) support.add(Item.of(Id.MESSENGER, "Open Meta\u2019s Messenger for calls", Action.MESSENGER));
        Item pin = local == null ? null : pin(chat, local.pinned);
        if (pin != null) support.add(pin);
        for (ChatManageFlow.Option option : new ChatManageFlow.Option[] {ChatManageFlow.Option.ARCHIVE,
                ChatManageFlow.Option.UNARCHIVE, ChatManageFlow.Option.RESTRICT, ChatManageFlow.Option.UNRESTRICT,
                ChatManageFlow.Option.BLOCK, ChatManageFlow.Option.UNBLOCK,
                ChatManageFlow.Option.DELETE, ChatManageFlow.Option.LEAVE}) {
            if (options.contains(option)) support.add(manage(option));
        }

        List<Section> sections = new ArrayList<>();
        sections.add(new Section(CUSTOMIZATION, Collections.unmodifiableList(customization)));
        sections.add(new Section(CHAT_INFO, Collections.unmodifiableList(info)));
        sections.add(new Section(SUPPORT, Collections.unmodifiableList(support)));
        return new ChatDetails(line(chat), mutedLine(deviceMuted, chat != null && chat.mutedAt(now)),
                notices(chat), Collections.unmodifiableList(buttons), Collections.unmodifiableList(sections));
    }

    /**
     * The short menu a long press on a chat in the list opens: actions on the chat as a whole, then
     * the way to the details screen.
     */
    static List<Item> menu(ChatManageFlow.Chat chat, boolean deviceMuted, boolean unread, long now) {
        return menu(chat, deviceMuted, unread, now, false);
    }

    /** {@code sending} is the account's "Allow sending" switch, which decides how far a mark reaches. */
    static List<Item> menu(ChatManageFlow.Chat chat, boolean deviceMuted, boolean unread, long now,
            boolean sending) {
        return menu(chat, deviceMuted, unread, now, sending, null);
    }

    /** {@code pinned} is null when the chat's pin cannot be read. */
    static List<Item> menu(ChatManageFlow.Chat chat, boolean deviceMuted, boolean unread, long now,
            boolean sending, Boolean pinned) {
        List<ChatManageFlow.Option> options = ChatManageFlow.options(chat);
        List<Item> items = new ArrayList<>();
        items.add(mute(chat, options, deviceMuted,
                options.contains(ChatManageFlow.Option.MUTE) && chat.mutedAt(now)));
        // A request or spam chat is not reported seen, and is not in the list this filters.
        if (chat != null && !chat.held()) {
            items.add(unread ? Item.of(Id.MARK, MARK_READ, Action.MARK_READ)
                    : Item.of(Id.MARK, sending && chat.known() && !chat.restricted ? MARK_UNREAD_ACCOUNT : MARK_UNREAD,
                            Action.MARK_UNREAD));
        }
        Item pin = pin(chat, pinned);
        if (pin != null) items.add(pin);
        for (ChatManageFlow.Option option : new ChatManageFlow.Option[] {ChatManageFlow.Option.ARCHIVE,
                ChatManageFlow.Option.UNARCHIVE, ChatManageFlow.Option.ACCEPT,
                ChatManageFlow.Option.RESTRICT, ChatManageFlow.Option.UNRESTRICT,
                ChatManageFlow.Option.BLOCK, ChatManageFlow.Option.UNBLOCK, ChatManageFlow.Option.DELETE,
                ChatManageFlow.Option.LEAVE}) {
            if (options.contains(option)) items.add(manage(option));
        }
        items.add(details());
        return Collections.unmodifiableList(items);
    }

    private static Item details() { return Item.of(Id.DETAILS, "Chat info", Action.DETAILS); }

    /**
     * The menu under the preview of a held chat, in Messenger's order: what a press of the chat's row is mostly
     * for comes first, and what cannot be taken back last. {@code floats} says whether chats can be bubbles here.
     */
    static List<Item> held(ChatManageFlow.Chat chat, boolean deviceMuted, boolean unread, long now,
            boolean sending, Boolean pinned, boolean floats) {
        List<Item> menu = new ArrayList<>(menu(chat, deviceMuted, unread, now, sending, pinned));
        Item group = group(chat);
        if (group != null) menu.add(group);
        // A chat that can be written to. The bubble checks again.
        if (floats && chat != null && chat.known() && !chat.held() && !chat.blocked)
            menu.add(Item.of(Id.BUBBLE, BUBBLE, Action.BUBBLE));
        List<Item> items = new ArrayList<>();
        for (Id id : new Id[] {Id.ACCEPT, Id.PIN, Id.ARCHIVE, Id.MUTE, Id.GROUP, Id.BUBBLE, Id.MARK, Id.DETAILS})
            for (Item item : menu) if (item.id == id) items.add(item);
        for (Item item : menu) if (!items.contains(item)) items.add(item);
        return Collections.unmodifiableList(items);
    }

    /** A new group with the person of a one-to-one, encrypted or not, whose name is saved. Neither held nor blocked. */
    private static Item group(ChatManageFlow.Chat chat) {
        if (chat == null || !chat.known() || chat.kind != 1 && chat.kind != 15 || chat.peer.isEmpty()
                || chat.held() || chat.blocked || chat.shownName().isEmpty()) return null;
        return Item.of(Id.GROUP, "Create group chat with " + chat.shownName(), Action.NEW_GROUP);
    }

    /** Pin or Unpin, for a chat of the main list alone: not an archived, held, restricted or unreadable one. */
    private static Item pin(ChatManageFlow.Chat chat, Boolean pinned) {
        if (chat == null || pinned == null || chat.held() || chat.restricted || chat.folder == 3) return null;
        return Item.of(Id.PIN, pinned ? UNPIN : PIN, pinned ? Action.UNPIN_CHAT : Action.PIN_CHAT);
    }

    /**
     * The switch for this chat alone. It only takes receipts away: with the account's switch off it
     * shows off and cannot be moved, whatever was chosen for the chat.
     */
    private static Item receipts(ChatManageFlow.Chat chat, Local local) {
        if (local == null || local.receiptsOff == null || chat == null || !chat.known() || chat.held()
                || chat.blocked) return null;
        if (chat.kind != 1 && chat.kind != 15 && !chat.inGroup() && !chat.sealedGroup()) return null;
        // A restricted person is sent none, whatever either switch says.
        if (chat.restricted) return Item.toggle(Id.READ_RECEIPTS, RECEIPTS, OFF_RESTRICTED,
                Action.DEVICE_RECEIPTS, false, false);
        boolean account = accountReceipts(chat.encrypted, local.sending, local.sharing);
        return Item.toggle(Id.READ_RECEIPTS, RECEIPTS, account ? THIS_DEVICE : OFF_IN_SETTINGS,
                Action.DEVICE_RECEIPTS, account && !local.receiptsOff, account);
    }

    /**
     * The item of a short menu that a named action on a list row stands for, or null when the chat
     * does not offer it. It is matched on the option too, so that an archive press can only ever
     * reach the archive item, and never a delete.
     */
    static Item of(List<Item> menu, Id id, ChatManageFlow.Option option) {
        for (Item item : menu) if (item.id == id && (option == null || item.option == option)) return item;
        return null;
    }

    /** Accept, restrict, unrestrict, block, unblock, archive, delete and leave, under the same labels wherever they appear. */
    private static Item manage(ChatManageFlow.Option option) {
        switch (option) {
            case ACCEPT: return Item.manage(Id.ACCEPT, label(option), option, false);
            case BLOCK: return Item.manage(Id.BLOCK, label(option), option, true);
            case UNBLOCK: return Item.manage(Id.BLOCK, label(option), option, false);
            case RESTRICT:
            case UNRESTRICT: return Item.manage(Id.RESTRICT, label(option), option, false);
            case ARCHIVE: return Item.manage(Id.ARCHIVE, label(option), option, false);
            case UNARCHIVE: return Item.manage(Id.ARCHIVE, label(option), option, false);
            case LEAVE: return Item.manage(Id.LEAVE, label(option), option, true);
            case DELETE: return Item.manage(Id.DELETE, label(option), option, true);
            default: throw new IllegalArgumentException("Not a chat action: " + option);
        }
    }

    static String label(ChatManageFlow.Option option) {
        switch (option) {
            case ACCEPT: return "Accept request";
            case BLOCK: return "Block";
            case UNBLOCK: return "Unblock";
            case RESTRICT: return "Restrict";
            case UNRESTRICT: return "Unrestrict";
            case ARCHIVE: return "Archive";
            case UNARCHIVE: return "Unarchive";
            case LEAVE: return "Leave group";
            case DELETE: return "Delete chat";
            case RESET_INVITE: return RESET_LINK;
            default: throw new IllegalArgumentException("Not a chat action: " + option);
        }
    }

    private static Item mute(ChatManageFlow.Chat chat, List<ChatManageFlow.Option> options,
            boolean deviceMuted, boolean accountMuted) {
        String label = deviceMuted || accountMuted ? "Unmute" : "Mute";
        return versions(Id.MUTE, label, "",
                Item.of(Id.MUTE, (deviceMuted ? "Unmute" : "Mute") + " messages on this device only",
                        Action.DEVICE_MUTE),
                options.contains(ChatManageFlow.Option.MUTE) ? Item.manage(Id.MUTE, accountMuted
                        ? "Muted on your account (all devices) · change" : "Mute on your account (all devices)",
                        ChatManageFlow.Option.MUTE, false) : null);
    }

    /** {@code everyone} is null where only this device's version applies. */
    private static Item versions(Id id, String label, String value, Item device, Item everyone) {
        List<Item> found = new ArrayList<>();
        found.add(device);
        if (everyone != null) found.add(everyone);
        String note = id == Id.MUTE ? "" : everyone == null ? value + THIS_DEVICE : value.replace(" · ", "");
        return Item.setting(id, label, note, found);
    }

    private static String mutedLine(boolean device, boolean account) {
        if (device && account) return "Muted on this device and on your account";
        if (device) return "Muted on this device";
        return account ? "Muted on your account (all devices)" : "";
    }

    private static List<String> notices(ChatManageFlow.Chat chat) {
        List<String> out = new ArrayList<>();
        if (chat == null || !chat.plain() || chat.held()) return out;
        if (chat.inGroup() && Boolean.TRUE.equals(chat.approval)) out.add(APPROVAL_ON);
        if (chat.disappearing) out.add(DISAPPEARING_ON);
        return out;
    }

    static String line(ChatManageFlow.Chat chat) {
        if (chat == null || !chat.known()) return "";
        if (chat.encrypted) return "End-to-end encrypted";
        String plain = "Not end-to-end encrypted";
        if (chat.kind != 2 || !chat.listed || chat.members.isEmpty()) return plain;
        int count = chat.members.size();
        return count + (count == 1 ? " member · " : " members · ") + plain;
    }
}
