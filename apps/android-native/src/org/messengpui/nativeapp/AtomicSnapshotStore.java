package org.messengpui.nativeapp;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;

/** A failed write/move leaves the last canonical file intact. Requires Android API26 atomic rename. */
public final class AtomicSnapshotStore {
    public interface Legacy { String load() throws Exception; }
    public interface Mover { void replace(File temporary, File destination) throws Exception; }
    private final File destination;
    private final Legacy legacy;
    private final Mover mover;
    public AtomicSnapshotStore(File destination, Legacy legacy) {
        this(destination, legacy, (temporary, target) -> Files.move(temporary.toPath(), target.toPath(),
                StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING));
    }
    public AtomicSnapshotStore(File destination, Legacy legacy, Mover mover) {
        this.destination=destination; this.legacy=legacy; this.mover=mover;
    }
    public String load() throws Exception {
        if (destination.exists()) return new String(Files.readAllBytes(destination.toPath()), StandardCharsets.UTF_8);
        // Do not delete/modify the old preference; first successful native transaction imports it.
        return legacy.load();
    }
    public void persist(String snapshot) throws Exception {
        File temporary=new File(destination.getPath()+".pending");
        try {
            try (FileOutputStream output=new FileOutputStream(temporary)) {
                output.write(snapshot.getBytes(StandardCharsets.UTF_8));
                output.getFD().sync();
            }
            mover.replace(temporary,destination);
        } finally {
            if (temporary.exists()) temporary.delete();
        }
    }
}
