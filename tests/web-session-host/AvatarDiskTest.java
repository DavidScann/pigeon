package org.messengpui.nativeapp;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.util.Arrays;

public final class AvatarDiskTest {
    private static int checks;
    private static void check(boolean success, String why) {
        if (!success) throw new AssertionError(why);
        checks++;
    }
    private static void bounded(File dir) {
        File[] files = dir.listFiles();
        check(files != null && files.length > 0 && files.length <= AvatarDisk.MAX_FILES, "file count");
        long size = 0;
        for (File f : files) {
            if (!f.getName().matches("[a-f0-9]{64}")) throw new AssertionError("path or temporary left");
            size += f.length();
        }
        check(size <= AvatarDisk.MAX_BYTES, "disk space");
    }
    public static void main(String[] args) throws IOException {
        File root = Files.createTempDirectory("avatar-test-").toFile();
        File dir = new File(root, ChatMedia.avatarDirectory("7"));
        try {
            AvatarDisk disk = new AvatarDisk(root,"7");
            byte[] payload = new byte[]{1,2,3,4};
            String key = "../untrusted";
            check(disk.read(key,1)==null && !dir.exists(),"a miss creates no files");
            check(!disk.write(key,0,payload) && !disk.write(key,1,new byte[0])
                    && !disk.write(key,1,new byte[AvatarDisk.MAX_IMAGE_BYTES+1]),"invalid inputs");
            check(disk.write(key,1,payload), "write");
            AvatarDisk.Entry entry = disk.read(key,1);
            check(entry.saved > 0 && Arrays.equals(entry.jpeg,payload), "read exact");
            check(disk.read(key,2)==null && disk.read("other",1)==null, "old version or other chat");
            check(disk.write(key,2,new byte[]{6}) && disk.read(key,1)==null, "atomic replacement");
            AvatarDisk reopened = new AvatarDisk(root,"7");
            check(Arrays.equals(reopened.read(key,2).jpeg,new byte[]{6}), "same link after restart");
            disk.forget(key,1);
            check(reopened.read(key,2)!=null,"late clear keeps a newer version");
            reopened.forget(key,2);
            check(disk.read(key,2)==null,"exact clear removes the old file");
            check(reopened.write(key,2,new byte[]{6}),"republish after clear");
            AvatarDisk other = new AvatarDisk(root,"11");
            check(other.read(key,2)==null && other.write(key,2,payload), "different account");
            File saved = new File(dir,ChatMedia.avatarKey(key));
            byte[] original = Files.readAllBytes(saved.toPath());
            for (int size : new int[]{0,2,8,12,15,16,18,1024}) {
                Files.write(saved.toPath(),Arrays.copyOf(original,size));
                check(disk.read(key,2)==null,"reject corrupt or truncated entry");
            }
            for (int i=0; i<AvatarDisk.MAX_FILES+75; ++i) {
                if (!disk.write("id"+i,5,payload)) throw new AssertionError("write failed");
            }
            bounded(dir);
            check(disk.read("id330",5)!=null, "last write remains");
            for (int i=0;i<50;i++) {
                if (!reopened.write("large"+i,9,new byte[AvatarDisk.MAX_IMAGE_BYTES])) throw new AssertionError("large entry");
            }
            bounded(dir);
            check(reopened.read("large49",9)!=null,"newest large entry remains");
            check(disk.write("last",11,payload), "second open instance");
            bounded(dir);
            AvatarDisk.clear(root,"7");
            check(!dir.exists() && !disk.current() && disk.read("last",11)==null, "clear removes old cache");
            check(!reopened.write("late",3,payload) && !dir.exists(),"late fetch cannot resurrect signed-out data");
            check(new AvatarDisk(root,"11").read(key,2)!=null,"sign-out preserves other account's files");
            check(new AvatarDisk(root,"7").write("fresh",13,payload),"a new login can cache");
        } finally {
            AvatarDisk.clear(root,"7");
            AvatarDisk.clear(root,"11");
            Files.delete(root.toPath());
        }
        System.out.println("AvatarDiskTest passed " + checks + " checks");
    }
}
