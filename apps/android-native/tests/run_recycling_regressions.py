#!/usr/bin/env python3
"""Offline production adapter binding/reuse tests; host doubles do not emulate ListView layout."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[3]
SHIMS = {
    "android/content/Context.java": """package android.content; public class Context {}""",
    "android/graphics/Color.java": """package android.graphics; public final class Color {public static final int WHITE=0xffffffff; public static int rgb(int r,int g,int b){return 0xff000000|r<<16|g<<8|b;}}""",
    "android/graphics/Typeface.java": """package android.graphics; public final class Typeface {public static final int NORMAL=0,BOLD=1; private final int style; private Typeface(int style){this.style=style;} public static Typeface create(String family,int style){return new Typeface(style);} public int getStyle(){return style;}}""",
    "android/graphics/drawable/Drawable.java": """package android.graphics.drawable; public class Drawable {public final int color,radius; public Drawable(int color,int radius){this.color=color;this.radius=radius;}}""",
    "android/text/TextUtils.java": """package android.text; public final class TextUtils {public enum TruncateAt {START,MIDDLE,END}}""",
    "android/view/Gravity.java": """package android.view; public final class Gravity {public static final int CENTER_VERTICAL=16,CENTER=17,RIGHT=5,LEFT=3;}""",
    "android/view/View.java": """package android.view;
import android.content.Context;import android.graphics.drawable.Drawable;
public class View {
 public static final int VISIBLE=0,INVISIBLE=4,GONE=8;
 public interface OnClickListener{void onClick(View view);} public interface OnLongClickListener{boolean onLongClick(View view);}
 private Object tag;private CharSequence description;private int visibility=VISIBLE;private boolean enabled=true,clickable;private OnClickListener click;private OnLongClickListener longClick;private ViewGroup.LayoutParams layout;private Drawable background;
 public View(Context context){} public void setTag(Object value){tag=value;}public Object getTag(){return tag;}
 public void setLayoutParams(ViewGroup.LayoutParams value){layout=value;}public ViewGroup.LayoutParams getLayoutParams(){return layout;}
 public void setPadding(int l,int t,int r,int b){} public void setBackground(Drawable value){background=value;}public Drawable getBackground(){return background;}
 public void setOnClickListener(OnClickListener value){click=value;if(value!=null)clickable=true;}public void setOnLongClickListener(OnLongClickListener value){longClick=value;}
 public boolean performClick(){if(!enabled||!clickable||click==null)return false;click.onClick(this);return true;}public boolean performLongClick(){return enabled&&longClick!=null&&longClick.onLongClick(this);}
 public void setContentDescription(CharSequence value){description=value;}public CharSequence getContentDescription(){return description;}
 public void setVisibility(int value){visibility=value;}public int getVisibility(){return visibility;}
 public void setEnabled(boolean value){enabled=value;}public boolean isEnabled(){return enabled;}
 public void setClickable(boolean value){clickable=value;}public boolean isClickable(){return clickable;}
} """,
    "android/view/ViewGroup.java": """package android.view;
import android.content.Context;import java.util.ArrayList;import java.util.List;
public class ViewGroup extends View {
 public static class LayoutParams {public int width,height;public LayoutParams(int w,int h){width=w;height=h;}}
 private final List<View> children=new ArrayList<>();public ViewGroup(Context context){super(context);}
 public void addView(View view){children.add(view);}public void addView(View view,LayoutParams layout){view.setLayoutParams(layout);children.add(view);}
 public View getChildAt(int position){return children.get(position);}public int getChildCount(){return children.size();}
} """,
    "android/widget/AbsListView.java": """package android.widget;import android.view.ViewGroup;public class AbsListView {public interface OnScrollListener {void onScrollStateChanged(AbsListView view,int state);void onScroll(AbsListView view,int first,int visible,int total);}public static class LayoutParams extends ViewGroup.LayoutParams {public LayoutParams(int w,int h){super(w,h);}}}""",
    "android/widget/BaseAdapter.java": """package android.widget;import android.view.View;import android.view.ViewGroup;public abstract class BaseAdapter {public abstract int getCount();public abstract Object getItem(int position);public abstract long getItemId(int position);public abstract View getView(int position,View recycled,ViewGroup parent);public boolean hasStableIds(){return false;}public int getViewTypeCount(){return 1;}public int getItemViewType(int position){return 0;}public boolean areAllItemsEnabled(){return true;}public boolean isEnabled(int position){return true;}public int redraws;public void notifyDataSetChanged(){redraws++;}}""",
    "android/widget/LinearLayout.java": """package android.widget;import android.content.Context;import android.view.ViewGroup;public class LinearLayout extends ViewGroup {public static final int VERTICAL=1;private int gravity,orientation;public LinearLayout(Context context){super(context);}public void setOrientation(int value){orientation=value;}public void setGravity(int value){gravity=value;}public int getGravity(){return gravity;}public static class LayoutParams extends ViewGroup.LayoutParams {public final float weight;public int topMargin;public LayoutParams(int w,int h){this(w,h,0);}public LayoutParams(int w,int h,float weight){super(w,h);this.weight=weight;}}}""",
    "android/widget/TextView.java": """package android.widget;import android.content.Context;import android.graphics.Typeface;import android.text.TextUtils;import android.view.View;public class TextView extends View {private CharSequence text="";private int color,gravity;private Typeface typeface;private boolean selectable;public TextView(Context context){super(context);}public void setText(CharSequence value){text=value;}public CharSequence getText(){return text;}public void setTextColor(int value){color=value;}public int getCurrentTextColor(){return color;}public void setTextSize(float value){}public void setTypeface(Typeface value){typeface=value;}public Typeface getTypeface(){return typeface;}public void setGravity(int value){gravity=value;}public int getGravity(){return gravity;}public void setMaxLines(int value){}public void setEllipsize(TextUtils.TruncateAt value){}public void setTextIsSelectable(boolean value){selectable=value;}public boolean isTextSelectable(){return selectable;}public void setMaxWidth(int value){}}""",
}


def run(*args):
    subprocess.run([str(arg) for arg in args], cwd=ROOT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "artifacts/native-recycling-host-tests")
    parser.add_argument("--sdk", type=Path, default=Path(os.environ.get("ANDROID_SDK_ROOT", os.environ.get("ANDROID_HOME", str(Path.home() / "Android/Sdk")))))
    parser.add_argument("--json-jar", type=Path, default=Path(os.environ.get("JSON_JAR", str(Path.home() / ".gradle/caches/modules-2/files-2.1/org.json/json/20180813/8566b2b0391d9d4479ea225645c6ed47ef17fe41/json-20180813.jar"))))
    args = parser.parse_args()
    output = args.output.resolve()
    android_jar = args.sdk.resolve() / "platforms/android-35/android.jar"
    json_jar = args.json_jar.resolve()
    if not android_jar.is_file() or not json_jar.is_file():
        raise SystemExit("Installed Android 35 and real org.json jars are required; no downloads are performed.")
    adapter = ROOT / "apps/android-native/src/org/messengpui/nativeapp/NativeChatAdapters.java"
    policy = ROOT / "apps/android-native/src/org/messengpui/nativeapp/NativeThreadViewportPolicy.java"
    test = ROOT / "apps/android-native/tests/recycling-host/NativeChatAdaptersTest.java"
    policy_test = ROOT / "apps/android-native/tests/recycling-host/NativeThreadViewportPolicyTest.java"
    sdk_classes, host_classes, shim_dir = [output / name for name in ["sdk-classes", "host-classes", "view-shims"]]
    for path in [sdk_classes, host_classes, shim_dir]:
        path.mkdir(parents=True, exist_ok=True)
    # First typecheck the production class against actual Android APIs, independently of doubles.
    run("javac", "--release", "8", "-Xlint:-options", "-classpath", str(android_jar) + os.pathsep + str(json_jar), "-d", sdk_classes, adapter, policy)
    sources = []
    for relative, content in SHIMS.items():
        path = shim_dir / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content + "\n")
        sources.append(path)
    run("javac", "--release", "8", "-Xlint:-options", "-classpath", json_jar, "-d", host_classes, *sources, adapter, policy, test, policy_test)
    run("java", "-cp", str(host_classes) + os.pathsep + str(json_jar), "org.messengpui.nativeapp.NativeChatAdaptersTest")
    run("java", "-cp", str(host_classes) + os.pathsep + str(json_jar), "org.messengpui.nativeapp.NativeThreadViewportPolicyTest")
    for path in [adapter, policy, test, policy_test, android_jar, json_jar]:
        print(hashlib.sha256(path.read_bytes()).hexdigest(), path)
    print("PASS Android API compilation and host production-adapter binding/recycling; Android ListView runtime untested")


if __name__ == "__main__":
    main()
