package org.messengpui.nativeapp;

/** The account's own m.me link, made from what is saved here. No Android types; nothing is asked of Messenger. */
final class OwnLink {
    private OwnLink() {}

    static final String TITLE = SettingsRows.OWN_LINK_ROW;
    static final String COPY = "Copy link", SHARE = "Share link", COPIED = "Link copied";

    /**
     * The link with the saved username when there is a usable one, else with the account's number, or null
     * when neither can stand in a link. {@code username} is empty when none is saved.
     */
    static String link(String username, String account) {
        if (username != null && username.matches("[A-Za-z0-9.]{1,64}") && !username.startsWith(".")
                && username.matches(".*[A-Za-z].*")) return "https://m.me/" + username;
        if (account != null && account.matches("[0-9]{1,32}")) return "https://m.me/" + account;
        return null;
    }
}
