package org.messengpui.nativeapp;

/** UI-thread token invalidated by a newer request, screen, pause or destroyed Activity. */
public final class UiRequestGate {
    private long generation;
    public long next() { return ++generation; }
    public long current() { return generation; }
    public boolean accepts(long token) { return generation==token; }
}
