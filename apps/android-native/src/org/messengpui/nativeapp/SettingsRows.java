package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * Which rows Settings has, in what order, under which labels and with which present value. No Android
 * types, so a host test can drive it. {@link WebSessionStatusActivity} supplies the facts and does
 * what a row asks for; {@link SettingsList} draws it.
 *
 * <p>Implementation choice: the grouping and order are not taken from a capture of Messenger. Labels
 * are Messenger's own where one fits. Messenger has one Active Status switch for the account,
 * which also decides whether others' status is shown; this app keeps its own choice to look at others'
 * on top of it, and follows the account's once that is known.
 */
final class SettingsRows {
    enum Id { REQUESTS, SPAM, ARCHIVED, DARK_MODE, APP_ICON, SOUNDS, BACKGROUND, LINKS, PREVIEWS, BUBBLES, APP_LOCK, LOCK_AFTER, ACTIVITY, SENDING,
            CONNECTION, LOG_OUT, DATA_SAVER, SAVE_PHOTOS, EMOTICONS, BLOCKED, RESTRICTED, DELIVERY, OWN_LINK,
            OWN_ACTIVE, SEE_ACTIVE, STORIES, RESTORE, VERSION, SETTINGS }

    /** Also the titles of the screens these two rows open. */
    static final String BLOCKED_ROW = "Blocked", RESTRICTED_ROW = "Restricted profiles",
            OWN_LINK_ROW = "Your QR code", DELIVERY_ROW = "Message delivery";
    static final String DELIVERY_NOTE = "Choose who can message you. Opens Facebook\u2019s settings.";
    /** Messenger's web client has no screen of its own for this either: it links to Facebook. */
    static final String DELIVERY_PAGE = "https://www.facebook.com/settings?tab=how_people_find_and_contact_you";

    /** The connection in one line. */
    enum Connection {
        LIVE("Connected"), CONNECTING("Connecting\u2026"), DISCONNECTED("Disconnected"), EXPIRED("Session expired"),
        FAILED("Connection failed"), SIGNED_OUT("Signed out"), SIGNING_OUT("Logging out\u2026");

        final String line;

        Connection(String line) { this.line = line; }
    }

    static final String PREFERENCES = "Preferences", PRIVACY = "Privacy & safety",
            ACCOUNT = "Account", EXPERIMENTAL = "Experimental";
    static final String STORIES_ROW = "Notes and stories", STORIES_NOTE = "Show them above your chats";
    static final String ACTIVE_STATUS = "Active status", SEE_ACTIVE_ROW = "See when others are active";
    static final String SEE_ACTIVE_NOTE = "This app does not show when you are active. Messenger may hide "
            + "others\u2019 status for that reason.";
    /** Once the account's own Active Status is known: on, then off. */
    static final String SEE_ACTIVE_KNOWN_NOTE = "Show when others are active or recently active";
    static final String SEE_ACTIVE_HIDDEN_NOTE = "Turn on Active Status to see when others are active";
    static final String SENDING_NOTE = "Send messages, attachments and reactions in supported chats. "
            + "Opening a chat without end-to-end encryption also marks it read for others. "
            + "If Messenger doesn't confirm a send, check your phone. The app never retries automatically.";
    /** Shown only while Android restricts the app: it then ends the connection soon after the app is left. */
    static final String BACKGROUND_ROW = "Restricted by Android", BACKGROUND_NOTE = "This phone stops the app in the "
            + "background, so new messages and notifications wait until you open it. Tap, then choose another "
            + "setting under battery usage.";
    static final String PREVIEWS_NOTE = "Show names and text in message notifications";
    static final String BUBBLES_ROW = "Bubbles", BUBBLES_NOTE = "Chats can float over other apps",
            BUBBLES_OFF = "Off in Android settings", BUBBLES_NEED = BUBBLES_NOTE + ". Needs Notification previews.";
    static final String ACTIVITY_NOTE = "Share typing and encrypted read receipts";
    static final String LOCK_NOTE = "Ask for your fingerprint, face or screen lock when you come back. It hides "
            + "the screen; it does not encrypt what is saved on this phone. Turning it on also turns off "
            + "notification previews and screenshots.";
    static final String DATA_SAVER_NOTE = "On mobile data and other metered networks, pictures and videos "
            + "load when you tap them";
    static final String ANDROID_SAVER_NOTE = DATA_SAVER_NOTE + ". On because of Android’s Data Saver.";
    static final String SAVE_PHOTOS_NOTE = "Save photos you receive";
    static final String SAVE_PHOTOS_OLD = SAVE_PHOTOS_NOTE + ". Needs Android 10 or later.";
    static final String EMOTICONS_ROW = "Convert emoticons", EMOTICONS_NOTE = "Turn :) into \uD83D\uDE42 as you type";
    static final String NO_SCREEN_LOCK = "Set a screen lock on this phone to use app lock.";

    /** What the signed-in screen knows right now. */
    static final String LINKS_ROW = "Messenger links",
            LINKS_NOTE = "Choose which links open in Pigeon";

    static final class Facts {
        Connection connection = Connection.CONNECTING;
        /** The chat lists can be opened. */
        boolean lists;
        /** This account's switches are shown, by the status screen's own rule. */
        boolean switches;
        boolean previews, sending, sharing;
        /** Android has bubbles, the choice made here, and whether Android lets this app use them. */
        boolean bubbles, bubblesChosen, bubblesAllowed;
        /** Data saver as chosen here, and Android's own for this app, which counts as on. */
        boolean dataSaver, androidSaver;
        /** "Save photos" as chosen, and whether this Android can do it without a permission. */
        boolean savePhotos, canSavePhotos;
        /** ":)" becomes an emoji as it is typed, on unless turned off. */
        boolean emoticons = true;
        /** "See when others are active", on unless turned off. */
        boolean seeActive = true;
        /** "Notes and stories", off unless turned on. */
        boolean stories;
        /** The account's own Active Status, unknown while it loads or when it could not be read. */
        ActiveStatus.State ownActive = ActiveStatus.State.UNKNOWN;
        /** A change of it is on its way. */
        boolean ownActiveBusy;
        /** An account is signed in, so app lock is offered. */
        boolean account;
        /** App lock is on, the phone has a screen lock to check, and the chosen delay in words. */
        boolean appLock, screenLock;
        String lockAfter = "";
        /** The build on this phone, or empty when Android does not say. */
        String version = "";
        /** Android lets the app post notifications. */
        boolean notifications;
        /** Android stops this app in the background. */
        boolean restricted;
        /** This Android has a screen for the links an app opens. */
        boolean links;
        /** A sign-out has already removed the account from this phone. */
        boolean loggedOut;
        DarkMode.Choice dark = DarkMode.Choice.SYSTEM;
        /** The launcher icon in use, or empty where there is no choice. */
        String appIcon = "";
    }

    static final class Row {
        final Id id;
        final String title;
        /** The quiet second line, or empty. */
        final String note;
        final boolean toggle, checked, enabled;
        /** Shown in the danger color. */
        final boolean danger;

        private Row(Id id, String title, String note, boolean toggle, boolean checked, boolean enabled,
                boolean danger) {
            this.id = id;
            this.title = title;
            this.note = note;
            this.toggle = toggle;
            this.checked = checked;
            this.enabled = enabled;
            this.danger = danger;
        }

        boolean same(Row other) {
            return other != null && id == other.id && title.equals(other.title) && note.equals(other.note)
                    && toggle == other.toggle && checked == other.checked && enabled == other.enabled
                    && danger == other.danger;
        }
    }

    static final class Section {
        final String heading;
        final List<Row> rows;

        private Section(String heading, List<Row> rows) {
            this.heading = heading;
            this.rows = Collections.unmodifiableList(rows);
        }
    }

    private SettingsRows() {}

    static List<Section> of(Facts facts) {
        boolean open = facts.connection != Connection.SIGNING_OUT;
        List<Section> sections = new ArrayList<>();
        boolean switches = facts.switches && open;
        List<Row> preferences = new ArrayList<>();
        preferences.add(row(Id.DARK_MODE, "Dark mode", facts.dark.label, open));
        if (!facts.appIcon.isEmpty()) preferences.add(row(Id.APP_ICON, "App icon", facts.appIcon, open));
        preferences.add(row(Id.SOUNDS, "Notifications & sounds",
                facts.notifications ? "On" : "Off in Android settings", open));
        if (facts.restricted) preferences.add(row(Id.BACKGROUND, BACKGROUND_ROW, BACKGROUND_NOTE, open));
        if (facts.links) preferences.add(row(Id.LINKS, LINKS_ROW, LINKS_NOTE, open));
        if (switches)
            preferences.add(toggle(Id.PREVIEWS, "Notification previews", PREVIEWS_NOTE, facts.previews, true));
        // Shown off while Android does not allow them: turning it on leads to Android's page.
        if (switches && facts.bubbles) preferences.add(toggle(Id.BUBBLES, BUBBLES_ROW,
                !facts.previews ? BUBBLES_NEED : facts.bubblesChosen && !facts.bubblesAllowed ? BUBBLES_OFF : BUBBLES_NOTE,
                facts.previews && facts.bubblesChosen && facts.bubblesAllowed, facts.previews));
        preferences.add(toggle(Id.DATA_SAVER, "Data saver",
                facts.androidSaver ? ANDROID_SAVER_NOTE : DATA_SAVER_NOTE,
                facts.dataSaver || facts.androidSaver, open && !facts.androidSaver));
        preferences.add(toggle(Id.SAVE_PHOTOS, "Save photos",
                facts.canSavePhotos ? SAVE_PHOTOS_NOTE : SAVE_PHOTOS_OLD,
                facts.canSavePhotos && facts.savePhotos, open && facts.canSavePhotos));
        preferences.add(toggle(Id.EMOTICONS, EMOTICONS_ROW, EMOTICONS_NOTE, facts.emoticons, open));
        sections.add(new Section(PREFERENCES, preferences));
        if (facts.account && open) {
            // Not known yet, or not readable: off and not to be pressed, with what this app has always said.
            boolean known = facts.ownActive != ActiveStatus.State.UNKNOWN;
            // With the account's own switch off Messenger shows no one's status either.
            boolean hidden = facts.ownActive == ActiveStatus.State.OFF;
            List<Row> active = new ArrayList<>();
            active.add(toggle(Id.OWN_ACTIVE, ActiveStatus.TITLE, known ? ActiveStatus.NOTE : ActiveStatus.FALLBACK_NOTE,
                    facts.ownActive == ActiveStatus.State.ON, known && !facts.ownActiveBusy));
            active.add(toggle(Id.SEE_ACTIVE, SEE_ACTIVE_ROW,
                    hidden ? SEE_ACTIVE_HIDDEN_NOTE : known ? SEE_ACTIVE_KNOWN_NOTE : SEE_ACTIVE_NOTE,
                    !hidden && facts.seeActive, !hidden));
            sections.add(new Section(ACTIVE_STATUS, active));
        }
        List<Row> privacy = new ArrayList<>();
        // Both read what is saved, so they are offered where the chat lists are.
        if (facts.account && facts.lists && open) {
            privacy.add(row(Id.BLOCKED, BLOCKED_ROW, "", true));
            privacy.add(row(Id.RESTRICTED, RESTRICTED_ROW, "", true));
            privacy.add(row(Id.RESTORE, RestoreHistory.TITLE, RestoreHistory.ROW_NOTE, true));
        }
        if (facts.account && open) {
            privacy.add(row(Id.DELIVERY, DELIVERY_ROW, DELIVERY_NOTE, true));
            // Without a screen lock there is nothing to check: it cannot be on, and the row says why.
            boolean usable = facts.screenLock;
            privacy.add(toggle(Id.APP_LOCK, "App lock", usable ? LOCK_NOTE : NO_SCREEN_LOCK,
                    usable && facts.appLock, usable));
            if (usable && facts.appLock) privacy.add(row(Id.LOCK_AFTER, "Lock after", facts.lockAfter, true));
        }
        if (switches) {
            // As the status screen had it: the choice is kept, and can change only while sending is on.
            privacy.add(toggle(Id.ACTIVITY, "Typing and read receipts",
                    facts.sending ? ACTIVITY_NOTE : ACTIVITY_NOTE + ". Needs Allow sending.",
                    facts.sharing, facts.sending));
            privacy.add(toggle(Id.SENDING, "Allow sending", SENDING_NOTE, facts.sending, true));
        }
        if (!privacy.isEmpty()) sections.add(new Section(PRIVACY, privacy));
        if (facts.account && open) sections.add(new Section(EXPERIMENTAL, Collections.singletonList(
                toggle(Id.STORIES, STORIES_ROW, STORIES_NOTE, facts.stories, true))));
        List<Row> account = new ArrayList<>();
        if (facts.account && facts.lists && open) account.add(row(Id.OWN_LINK, OWN_LINK_ROW, "", true));
        account.add(row(Id.CONNECTION, "Connection", facts.connection.line, open));
        if (!facts.loggedOut)
            account.add(new Row(Id.LOG_OUT, "Log out", "", false, false, open, true));
        if (!facts.version.isEmpty()) account.add(row(Id.VERSION, "App version", facts.version, false));
        sections.add(new Section(ACCOUNT, account));
        return Collections.unmodifiableList(sections);
    }

    /** The rows of the Menu page, under the account: the lists Chats leaves out, and Settings. */
    static List<Section> menu() {
        List<Row> rows = new ArrayList<>();
        rows.add(row(Id.REQUESTS, "Message requests", "", true));
        rows.add(row(Id.ARCHIVED, "Archive", "", true));
        rows.add(row(Id.SPAM, "Spam", "", true));
        rows.add(row(Id.SETTINGS, "Settings", "", true));
        return Collections.singletonList(new Section("", rows));
    }

    private static Row row(Id id, String title, String note, boolean enabled) {
        return new Row(id, title, note, false, false, enabled, false);
    }

    private static Row toggle(Id id, String title, String note, boolean checked, boolean enabled) {
        return new Row(id, title, note, true, checked, enabled, false);
    }

    /**
     * @param starting the service was asked to start a moment ago and may not have reported yet
     * @param status the session's phase while it runs, or null before it reported
     * @param error the reason of a failed session, or empty
     * @param permanent Facebook ended the session, so reconnecting cannot help
     */
    static Connection connection(boolean signingOut, boolean signedOut, MessengerSyncState.Phase phase,
            boolean starting, String status, String error, boolean permanent) {
        if (signingOut) return Connection.SIGNING_OUT;
        if (signedOut) return Connection.SIGNED_OUT;
        switch (phase) {
            case STARTING: return Connection.CONNECTING;
            case IDLE: return starting ? Connection.CONNECTING : Connection.DISCONNECTED;
            case NO_SESSION: return Connection.SIGNED_OUT;
            case BROKEN: return Connection.FAILED;
            default: break;
        }
        if (status == null) return Connection.CONNECTING;
        switch (status) {
            case "live": return Connection.LIVE;
            case "starting": case "bootstrapping": case "connecting": case "syncing": return Connection.CONNECTING;
            case "disconnected": return permanent ? Connection.EXPIRED : Connection.DISCONNECTED;
            case "failed":
                return "logged_out".equals(error) || "invalid_session".equals(error) ? Connection.EXPIRED
                        : Connection.FAILED;
            default: return Connection.DISCONNECTED;
        }
    }

    /** A saved name fit to show, or empty: never an account number. */
    static String accountName(String saved, String account) {
        String name = saved == null ? "" : saved.trim();
        if (name.equals(account)) return "";
        for (int i = 0; i < name.length(); i++) {
            char c = name.charAt(i);
            if (c < '0' || c > '9') return name;
        }
        return "";
    }
}
