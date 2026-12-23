package org.messengpui.nativeapp;

/**
 * Reply and react for the message the media viewer is showing, on the chat's own paths and rules. Made for one
 * look at the message: everything is checked again when it is used, and refused if the chat has changed.
 */
interface ViewerAnswer {
    /** False while the composer is editing another message, as from the held message. */
    boolean replies();

    /** Quotes the message in the composer. The viewer has to be closed for it to be seen. */
    boolean reply();

    /** The account's reaction on it, or null. */
    String mine();

    /** One request; the reaction already there takes it off. */
    boolean react(String emoji);

    /** Opens the full picker and hands back one emoji. */
    void another(java.util.function.Consumer<String> chosen);
}
