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
import android.os.Handler;
import android.os.HandlerThread;
import android.view.Surface;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;

/**
 * Takes the decoder's pictures as a texture and draws each, at the encoder's size, onto the encoder's input
 * surface with its own time. The pictures stay in graphics memory. Made and used on the converting thread; only
 * the notice that a picture has arrived comes on another.
 */
final class VideoScreen implements VideoCodecs.Screen {
    private final float[] transform = new float[16];
    private EGLDisplay display = EGL14.EGL_NO_DISPLAY;
    private EGLContext context = EGL14.EGL_NO_CONTEXT;
    private EGLSurface window = EGL14.EGL_NO_SURFACE;
    private boolean initialized;
    private HandlerThread listening;
    private SurfaceTexture texture;
    private Surface surface;
    private int transformAt, textureName;
    private volatile boolean arrived;

    /** Where the decoder renders. */
    Surface surface() { return surface; }

    static VideoScreen open(Surface encoder, int width, int height, double shrunk) throws IOException {
        VideoScreen screen = new VideoScreen();
        boolean opened = false;
        try {
            screen.prepare(encoder, width, height, shrunk);
            opened = true;
            return screen;
        } finally {
            if (!opened) screen.close();
        }
    }

    private static void require(boolean ok) throws IOException {
        if (!ok) throw new IOException("Video surface unavailable");
    }

    private static int shader(int kind, String source) throws IOException {
        int shader = GLES20.glCreateShader(kind);
        GLES20.glShaderSource(shader, source);
        GLES20.glCompileShader(shader);
        int[] result = new int[1];
        GLES20.glGetShaderiv(shader, GLES20.GL_COMPILE_STATUS, result, 0);
        require(result[0] != 0);
        return shader;
    }

    private void prepare(Surface encoder, int width, int height, double shrunk) throws IOException {
        display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        require(!EGL14.EGL_NO_DISPLAY.equals(display));
        int[] version = new int[2];
        initialized = EGL14.eglInitialize(display, version, 0, version, 1);
        require(initialized);
        // Without alpha a software encoder is handed a format it takes for another, and makes noise of it.
        int[] wanted = {EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8, EGL14.EGL_ALPHA_SIZE, 8,
                EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGL14.EGL_SURFACE_TYPE, EGL14.EGL_WINDOW_BIT,
                EGLExt.EGL_RECORDABLE_ANDROID, 1, EGL14.EGL_NONE};
        EGLConfig[] configs = new EGLConfig[1];
        int[] result = new int[1];
        require(EGL14.eglChooseConfig(display, wanted, 0, configs, 0, 1, result, 0) && result[0] > 0);
        context = EGL14.eglCreateContext(display, configs[0], EGL14.EGL_NO_CONTEXT,
                new int[] {EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE}, 0);
        require(context != null && !EGL14.EGL_NO_CONTEXT.equals(context));
        window = EGL14.eglCreateWindowSurface(display, configs[0], encoder, new int[] {EGL14.EGL_NONE}, 0);
        require(window != null && !EGL14.EGL_NO_SURFACE.equals(window));
        require(EGL14.eglMakeCurrent(display, window, window, context));
        int program = GLES20.glCreateProgram();
        int vertex = shader(GLES20.GL_VERTEX_SHADER,
                "attribute vec2 point; uniform mat4 turn; uniform vec2 near; varying vec2 a,b,c,d;"
                + "vec2 at(vec2 off){return (turn*vec4(point*0.5+0.5+off,0.,1.)).xy;}"
                + "void main(){gl_Position=vec4(point,0.,1.); a=at(near); b=at(-near);"
                + "c=at(vec2(near.x,-near.y)); d=at(vec2(-near.x,near.y));}");
        // One sample covers two pixels each way. A picture made smaller than that needs four, or fine lines go ragged.
        boolean four = shrunk > 2.1;
        int fragment = shader(GLES20.GL_FRAGMENT_SHADER,
                "#extension GL_OES_EGL_image_external : require\n"
                + "precision mediump float; varying vec2 a,b,c,d; uniform samplerExternalOES picture;"
                + "void main(){gl_FragColor=" + (four ? "0.25*(texture2D(picture,a)+texture2D(picture,b)"
                + "+texture2D(picture,c)+texture2D(picture,d))" : "texture2D(picture,a)") + ";}");
        GLES20.glAttachShader(program, vertex);
        GLES20.glAttachShader(program, fragment);
        GLES20.glBindAttribLocation(program, 0, "point");
        GLES20.glLinkProgram(program);
        GLES20.glGetProgramiv(program, GLES20.GL_LINK_STATUS, result, 0);
        require(result[0] != 0);
        GLES20.glUseProgram(program);
        GLES20.glUniform2f(GLES20.glGetUniformLocation(program, "near"), four ? 0.25f / width : 0,
                four ? 0.25f / height : 0);
        transformAt = GLES20.glGetUniformLocation(program, "turn");
        GLES20.glUniform1i(GLES20.glGetUniformLocation(program, "picture"), 0);
        GLES20.glDeleteShader(vertex);
        GLES20.glDeleteShader(fragment);
        FloatBuffer corners = ByteBuffer.allocateDirect(8 * 4).order(ByteOrder.nativeOrder()).asFloatBuffer();
        corners.put(new float[] {-1, -1, 1, -1, -1, 1, 1, 1}).position(0);
        GLES20.glGenBuffers(1, result, 0);
        GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, result[0]);
        GLES20.glBufferData(GLES20.GL_ARRAY_BUFFER, 8 * 4, corners, GLES20.GL_STATIC_DRAW);
        GLES20.glEnableVertexAttribArray(0);
        GLES20.glVertexAttribPointer(0, 2, GLES20.GL_FLOAT, false, 0, 0);
        GLES20.glViewport(0, 0, width, height);
        GLES20.glGenTextures(1, result, 0);
        textureName = result[0];
        GLES20.glActiveTexture(GLES20.GL_TEXTURE0);
        GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, textureName);
        GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR);
        GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_LINEAR);
        GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_CLAMP_TO_EDGE);
        GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GLES20.GL_TEXTURE_WRAP_T, GLES20.GL_CLAMP_TO_EDGE);
        require(GLES20.glGetError() == GLES20.GL_NO_ERROR);
        listening = new HandlerThread("video-frames");
        listening.start();
        texture = new SurfaceTexture(textureName);
        texture.setOnFrameAvailableListener(ready -> arrived = true, new Handler(listening.getLooper()));
        surface = new Surface(texture);
    }

    @Override public boolean arrived() { return arrived; }

    @Override public void draw(long timeUs) throws IOException {
        arrived = false;
        texture.updateTexImage();
        texture.getTransformMatrix(transform);
        GLES20.glUniformMatrix4fv(transformAt, 1, false, transform, 0);
        GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4);
        require(GLES20.glGetError() == GLES20.GL_NO_ERROR);
        require(EGLExt.eglPresentationTimeANDROID(display, window, timeUs * 1000));
        require(EGL14.eglSwapBuffers(display, window));
    }

    @Override public void close() {
        if (surface != null) surface.release();
        surface = null;
        if (texture != null) texture.release();
        texture = null;
        if (listening != null) listening.quitSafely();
        listening = null;
        if (!initialized) return;
        initialized = false;
        EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        if (window != null && !EGL14.EGL_NO_SURFACE.equals(window)) EGL14.eglDestroySurface(display, window);
        // This context is unshared. Its texture, buffer and program die with it.
        if (context != null && !EGL14.EGL_NO_CONTEXT.equals(context)) EGL14.eglDestroyContext(display, context);
        EGL14.eglReleaseThread();
        EGL14.eglTerminate(display);
    }
}
