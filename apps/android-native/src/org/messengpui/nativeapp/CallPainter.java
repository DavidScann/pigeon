package org.messengpui.nativeapp;

import android.graphics.SurfaceTexture;
import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLExt;
import android.opengl.EGLSurface;
import android.opengl.GLES11Ext;
import android.opengl.GLES20;
import android.opengl.Matrix;
import android.view.Surface;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.util.HashMap;
import java.util.Map;

/** Draws the camera's picture upright onto surfaces, and fills them. Used on one thread only. */
final class CallPainter {
    /** So that a surface may be an encoder's: {@code EGL_RECORDABLE_ANDROID}. */
    private static final int RECORDABLE = 0x3142;
    private static final String PLACES = "attribute vec2 at; uniform mat4 from; varying vec2 there;"
            + "void main() { gl_Position = vec4(at * 2.0 - 1.0, 0.0, 1.0); there = (from * vec4(at, 0.0, 1.0)).xy; }";
    private static final String COLORS = "#extension GL_OES_EGL_image_external : require\n"
            + "precision mediump float; varying vec2 there; uniform samplerExternalOES camera;"
            + "void main() { gl_FragColor = texture2D(camera, there); }";

    private final EGLDisplay display;
    private final EGLConfig config;
    private final EGLContext context;
    private final EGLSurface nowhere;
    private final Map<Surface, EGLSurface> surfaces = new HashMap<>();
    private final int texture, program;
    /** Kept, since OpenGL reads it anew each time and does not hold on to it. */
    private final FloatBuffer corners = ByteBuffer.allocateDirect(32).order(ByteOrder.nativeOrder()).asFloatBuffer();
    private final float[] camera = new float[16], from = new float[16], part = new float[16];
    private int width = 16, height = 9, turned;
    private boolean front;

    CallPainter() {
        display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        int[] version = new int[2], many = new int[1], name = new int[1];
        check(EGL14.eglInitialize(display, version, 0, version, 1));
        EGLConfig[] found = new EGLConfig[1];
        check(EGL14.eglChooseConfig(display, new int[]{EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8, EGL14.EGL_ALPHA_SIZE, 8,
                EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGL14.EGL_SURFACE_TYPE, EGL14.EGL_WINDOW_BIT | EGL14.EGL_PBUFFER_BIT,
                RECORDABLE, 1, EGL14.EGL_NONE}, 0, found, 0, 1, many, 0) && many[0] > 0);
        config = found[0];
        context = EGL14.eglCreateContext(display, config, EGL14.EGL_NO_CONTEXT, new int[]{EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE}, 0);
        nowhere = EGL14.eglCreatePbufferSurface(display, config, new int[]{EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE}, 0);
        check(EGL14.eglMakeCurrent(display, nowhere, nowhere, context));
        program = GLES20.glCreateProgram();
        GLES20.glAttachShader(program, shader(GLES20.GL_VERTEX_SHADER, PLACES));
        GLES20.glAttachShader(program, shader(GLES20.GL_FRAGMENT_SHADER, COLORS));
        GLES20.glLinkProgram(program);
        GLES20.glGetProgramiv(program, GLES20.GL_LINK_STATUS, many, 0);
        check(many[0] != 0);
        GLES20.glUseProgram(program);
        corners.put(new float[]{0, 0, 1, 0, 0, 1, 1, 1}).position(0);
        int at = GLES20.glGetAttribLocation(program, "at");
        GLES20.glEnableVertexAttribArray(at);
        GLES20.glVertexAttribPointer(at, 2, GLES20.GL_FLOAT, false, 0, corners);
        GLES20.glGenTextures(1, name, 0);
        texture = name[0];
        GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, texture);
        for (int filter : new int[]{GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_TEXTURE_MAG_FILTER})
            GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, filter, GLES20.GL_LINEAR);
        for (int edge : new int[]{GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_TEXTURE_WRAP_T})
            GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, edge, GLES20.GL_CLAMP_TO_EDGE);
    }

    private static int shader(int kind, String text) {
        int made = GLES20.glCreateShader(kind);
        GLES20.glShaderSource(made, text);
        GLES20.glCompileShader(made);
        return made;
    }

    private static void check(boolean worked) { if (!worked) throw new IllegalStateException("No way to draw"); }

    /** Where the camera puts its pictures. */
    int texture() { return texture; }

    /** What the camera's pictures are like, as its sensor sees them. */
    void takes(int width, int height, int sensor, boolean front) {
        boolean lies = sensor % 180 != 0;
        this.width = lies ? height : width;
        this.height = lies ? width : height;
        this.front = front;
    }

    boolean front() { return front; }

    /** Whether the picture is higher than wide, the way the phone is held. */
    boolean tall() { return (turned % 2 == 0) == height > width; }

    /** Takes the camera's latest picture. {@code turned} is the {@code Surface.ROTATION_…} of the screen. */
    void take(SurfaceTexture taken, int turned) {
        this.turned = turned;
        check(EGL14.eglMakeCurrent(display, nowhere, nowhere, context));
        taken.updateTexImage();
        taken.getTransformMatrix(camera);
    }

    /** Fills all of {@code to}, as in a mirror or not. False when it is gone. */
    boolean paint(Surface to, boolean mirror, long nanos) {
        EGLSurface surface = surfaces.get(to);
        if (surface == null) {
            if (!to.isValid()) return false;
            try { surface = EGL14.eglCreateWindowSurface(display, config, to, new int[]{EGL14.EGL_NONE}, 0); } catch (IllegalArgumentException gone) { return false; }
            if (surface == null || surface == EGL14.EGL_NO_SURFACE) return false;
            surfaces.put(to, surface);
        }
        if (!EGL14.eglMakeCurrent(display, surface, surface, context)) return false;
        int[] size = new int[2];
        EGL14.eglQuerySurface(display, surface, EGL14.EGL_WIDTH, size, 0);
        EGL14.eglQuerySurface(display, surface, EGL14.EGL_HEIGHT, size, 1);
        GLES20.glViewport(0, 0, size[0], size[1]);
        place(from, camera, tall() ? Math.min(width, height) : Math.max(width, height), tall() ? Math.max(width, height) : Math.min(width, height),
                size[0], size[1], turned, mirror != front);
        GLES20.glUniformMatrix4fv(GLES20.glGetUniformLocation(program, "from"), 1, false, from, 0);
        GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4);
        if (nanos > 0) EGLExt.eglPresentationTimeANDROID(display, surface, nanos);
        return EGL14.eglSwapBuffers(display, surface);
    }

    /**
     * Where in the camera's picture each point of a surface is. The camera's own matrix sets it upright for a phone that is
     * held upright, and shows the front one as in a mirror already, which {@code flip} undoes.
     */
    private void place(float[] into, float[] camera, int width, int height, int w, int h, int turned, boolean flip) {
        float wide = (float) width * h, high = (float) height * w;
        Matrix.setIdentityM(part, 0);
        Matrix.translateM(part, 0, .5f, .5f, 0);
        Matrix.rotateM(part, 0, -90 * turned, 0, 0, 1);
        Matrix.scaleM(part, 0, (flip ? -1 : 1) * Math.min(1, high / wide), Math.min(1, wide / high), 1);
        Matrix.translateM(part, 0, -.5f, -.5f, 0);
        Matrix.multiplyMM(into, 0, camera, 0, part, 0);
    }

    /** {@code surface} is not drawn on any more. */
    void forget(Surface surface) {
        EGLSurface was = surfaces.remove(surface);
        if (was == null) return;
        EGL14.eglMakeCurrent(display, nowhere, nowhere, context);
        EGL14.eglDestroySurface(display, was);
    }

    void end() {
        EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        for (EGLSurface each : surfaces.values()) EGL14.eglDestroySurface(display, each);
        surfaces.clear();
        EGL14.eglDestroySurface(display, nowhere);
        EGL14.eglDestroyContext(display, context);
        EGL14.eglReleaseThread();
    }
}
