package org.messengpui.nativeapp;

import android.graphics.Bitmap;
import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLExt;
import android.opengl.EGLSurface;
import android.opengl.GLES20;
import android.opengl.GLUtils;
import android.view.Surface;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;

/** A private GLES 2 context on the conversion worker. Reuse a single texture and
 * supply each frame's source time to the encoder, independently of rendering speed. */
final class GifEncoderSurface implements AutoCloseable {
    private EGLDisplay display = EGL14.EGL_NO_DISPLAY;
    private EGLContext context = EGL14.EGL_NO_CONTEXT;
    private EGLSurface surface = EGL14.EGL_NO_SURFACE;
    private boolean initialized, current;

    static GifEncoderSurface open(Surface output, Bitmap frame) throws IOException {
        GifEncoderSurface encoder = new GifEncoderSurface();
        try {
            encoder.prepare(output, frame);
            return encoder;
        } catch (IOException | RuntimeException | Error failure) {
            encoder.close();
            throw failure;
        }
    }

    private static void require(boolean ok) throws IOException {
        if (!ok) throw new IOException("GIF encoder surface unavailable");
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

    private void prepare(Surface output, Bitmap frame) throws IOException {
        display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        require(!EGL14.EGL_NO_DISPLAY.equals(display));
        int[] version = new int[2];
        initialized = EGL14.eglInitialize(display, version, 0, version, 1);
        require(initialized);
        int[] attributes = {
            EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8,
            EGL14.EGL_ALPHA_SIZE, 8,
            EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT,
            EGL14.EGL_SURFACE_TYPE, EGL14.EGL_WINDOW_BIT,
            EGLExt.EGL_RECORDABLE_ANDROID, 1, EGL14.EGL_NONE
        };
        EGLConfig[] configs = new EGLConfig[1];
        int[] result = new int[1];
        require(EGL14.eglChooseConfig(display, attributes, 0, configs, 0, 1, result, 0) && result[0] > 0);
        context = EGL14.eglCreateContext(display, configs[0], EGL14.EGL_NO_CONTEXT,
                new int[]{EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE}, 0);
        require(context != null && !EGL14.EGL_NO_CONTEXT.equals(context));
        surface = EGL14.eglCreateWindowSurface(display, configs[0], output, new int[]{EGL14.EGL_NONE}, 0);
        require(surface != null && !EGL14.EGL_NO_SURFACE.equals(surface));
        current = EGL14.eglMakeCurrent(display, surface, surface, context);
        require(current);
        int program = GLES20.glCreateProgram();
        int vertex = shader(GLES20.GL_VERTEX_SHADER,
                "attribute vec2 point; varying vec2 uv; void main(){gl_Position=vec4(point,0.,1.);"
                + "uv=vec2(point.x,-point.y)*0.5+0.5;}");
        int fragment = shader(GLES20.GL_FRAGMENT_SHADER,
                "precision mediump float; varying vec2 uv; uniform sampler2D image;"
                + "void main(){gl_FragColor=texture2D(image,uv);}");
        GLES20.glAttachShader(program, vertex);
        GLES20.glAttachShader(program, fragment);
        GLES20.glBindAttribLocation(program, 0, "point");
        GLES20.glLinkProgram(program);
        GLES20.glGetProgramiv(program, GLES20.GL_LINK_STATUS, result, 0);
        require(result[0] != 0);
        GLES20.glUseProgram(program);
        GLES20.glActiveTexture(GLES20.GL_TEXTURE0);
        GLES20.glUniform1i(GLES20.glGetUniformLocation(program, "image"), 0);
        GLES20.glDeleteShader(vertex);
        GLES20.glDeleteShader(fragment);
        // Keep vertices in this context's buffer, never a pointer to temporary Java memory.
        FloatBuffer vertices = ByteBuffer.allocateDirect(8*4).order(ByteOrder.nativeOrder()).asFloatBuffer();
        vertices.put(new float[]{-1,-1, 1,-1, -1,1, 1,1}).position(0);
        GLES20.glGenBuffers(1, result, 0);
        GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, result[0]);
        GLES20.glBufferData(GLES20.GL_ARRAY_BUFFER, 8*4, vertices, GLES20.GL_STATIC_DRAW);
        GLES20.glEnableVertexAttribArray(0);
        GLES20.glVertexAttribPointer(0, 2, GLES20.GL_FLOAT, false, 0, 0);
        GLES20.glViewport(0, 0, frame.getWidth(), frame.getHeight());
        GLES20.glGenTextures(1, result, 0);
        GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, result[0]);
        GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_NEAREST);
        GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_NEAREST);
        GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_CLAMP_TO_EDGE);
        GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_WRAP_T, GLES20.GL_CLAMP_TO_EDGE);
        GLES20.glTexImage2D(GLES20.GL_TEXTURE_2D, 0, GLES20.GL_RGBA, frame.getWidth(), frame.getHeight(),
                0, GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, null);
        require(GLES20.glGetError() == GLES20.GL_NO_ERROR);
    }

    void post(Bitmap frame, long presentationUs) throws IOException {
        GLUtils.texSubImage2D(GLES20.GL_TEXTURE_2D, 0, 0, 0, frame);
        GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT);
        GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4);
        require(GLES20.glGetError() == GLES20.GL_NO_ERROR);
        if (presentationUs == 0) {
            ByteBuffer pixel = ByteBuffer.allocateDirect(4);
            GLES20.glReadPixels(0, frame.getHeight()-1, 1, 1, GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, pixel);
            int expected = frame.getPixel(0,0);
            for (int i=0; i<3; ++i) {
                require(Math.abs((pixel.get(i) & 255) - ((expected >> (16-i*8)) & 255)) <= 2);
            }
        }
        require(EGLExt.eglPresentationTimeANDROID(display, surface, presentationUs * 1000L));
        require(EGL14.eglSwapBuffers(display, surface));
    }

    @Override public void close() {
        if (!initialized) return;
        if (current) EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        if (surface != null && !EGL14.EGL_NO_SURFACE.equals(surface)) EGL14.eglDestroySurface(display, surface);
        // This context is unshared. Its texture, buffers and program die with it.
        if (context != null && !EGL14.EGL_NO_CONTEXT.equals(context)) EGL14.eglDestroyContext(display, context);
        EGL14.eglReleaseThread();
        EGL14.eglTerminate(display);
        initialized = false;
    }
}
