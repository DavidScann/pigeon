package org.messengpui.nativeapp;

import java.io.Closeable;
import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;

/**
 * As much of the phone's readers, codecs and writer as making one video smaller uses, for one source. No Android
 * types; {@link AndroidVideo} is the phone's, and a host test stands in for it.
 *
 * <p>No call here waits long. Everything runs on one thread, and whatever is handed out is closed there, once.
 */
interface VideoCodecs {
    /** A sample or a codec's output. */
    final class Packet {
        int offset, size;
        long timeUs;
        /** A key frame; codec setup rather than media; the last one. */
        boolean key, config, end;

        void set(int offset, int size, long timeUs, boolean key, boolean config, boolean end) {
            this.offset = offset;
            this.size = size;
            this.timeUs = timeUs;
            this.key = key;
            this.config = config;
            this.end = end;
        }
    }

    /** One track of the source, read from its start. */
    interface Track extends Closeable {
        /** Given to a decoder or to the writer. */
        Object format();
        /** The first sample's time and the track's length. */
        long firstUs();
        long durationUs();
        /** The most one sample may be. */
        int largest();
        /** Puts the next sample at the start of {@code into} and moves on. False at the end. */
        boolean read(ByteBuffer into, Packet packet) throws IOException;
        @Override void close();
    }

    /** A started decoder or encoder. */
    interface Codec extends Closeable {
        int NOTHING = -1, FORMAT = -2;
        /** A free input buffer, or null. The same one until it is queued. */
        ByteBuffer input() throws IOException;
        /** Hands over the buffer {@link #input} gave. */
        void queue(int size, long timeUs, boolean end) throws IOException;
        /** The end of an encoder that is fed by a {@link Screen}. */
        void end() throws IOException;
        /** An output buffer's number with {@code packet} filled in, or {@link #NOTHING} or {@link #FORMAT}. */
        int output(Packet packet) throws IOException;
        ByteBuffer buffer(int index) throws IOException;
        /** What comes out, once {@link #output} has said {@link #FORMAT}. */
        Object format() throws IOException;
        /** Gives the buffer back. {@code render} sends a picture to the decoder's screen. */
        void release(int index, boolean render) throws IOException;
        @Override void close();
    }

    /** Where decoded pictures go to be drawn, at the encoder's size. */
    interface Screen extends Closeable {
        /** Whether the picture last rendered has arrived. */
        boolean arrived() throws IOException;
        /** Draws it for the encoder, at this time. */
        void draw(long timeUs) throws IOException;
        @Override void close();
    }

    interface Muxer extends Closeable {
        int add(Object format) throws IOException;
        void start() throws IOException;
        void write(int track, ByteBuffer data, Packet packet) throws IOException;
        /** Completes the file. */
        void finish() throws IOException;
        @Override void close();
    }

    /** What the source is. */
    VideoRules.Facts facts() throws IOException;

    /** A new reader of the picture or the sound, or null when there is none. */
    Track track(boolean video) throws IOException;

    /** The nearest size the encoder takes. */
    int[] size(int width, int height) throws IOException;

    Codec videoEncoder(int width, int height, int bitsPerSecond, int fps) throws IOException;

    Screen screen(Codec encoder, int width, int height, double shrunk) throws IOException;

    /** Draws on {@code screen}. {@code toneMap} asks for normal colour and fails when it cannot be had. */
    Codec videoDecoder(Object format, Screen screen, boolean toneMap) throws IOException;

    Codec audioDecoder(Object format) throws IOException;

    /** Samples a second and channels of a decoder's 16-bit output. */
    int[] pcm(Object format) throws IOException;

    Codec audioEncoder(int rate, int channels, int bitsPerSecond) throws IOException;

    Muxer muxer(File out, int rotation) throws IOException;

    /** What a finished file is, read from it again. */
    VideoRules.Facts check(File made) throws IOException;

    /**
     * Whether a finished file shows what the source shows, by a few small pictures of both. A codec or a graphics
     * driver can make noise without any error.
     */
    boolean alike(File made, VideoRules.Facts source) throws IOException;
}
