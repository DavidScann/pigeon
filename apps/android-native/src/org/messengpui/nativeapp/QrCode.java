package org.messengpui.nativeapp;

/**
 * A QR code of a short byte string, for showing an invite link to another phone's camera. Byte mode at
 * error correction level M, versions 1 to 40, from the published symbol layout (ISO/IEC 18004). No
 * Android types.
 */
final class QrCode {
    private QrCode() {}

    /** Check codewords per block and the number of blocks at level M, by version. */
    private static final int[] CHECK = {10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26,
            26, 26, 26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28};
    private static final int[] BLOCKS = {1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17,
            17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49};

    /** The symbol as dark modules, {@code [row][column]}, or null when the bytes do not fit. */
    static boolean[][] encode(byte[] data) {
        if (data == null) return null;
        int version = 1;
        while (version <= 40 && 4 + lengthBits(version) + 8L * data.length > 8L * capacity(version)) version++;
        if (version > 40) return null;
        Grid grid = new Grid(version);
        grid.place(interleave(version, codewords(version, data)));
        return grid.masked();
    }

    private static int lengthBits(int version) { return version < 10 ? 8 : 16; }

    private static int rawCodewords(int version) {
        int modules = (16 * version + 128) * version + 64;
        if (version >= 2) {
            int align = version / 7 + 2;
            modules -= (25 * align - 10) * align - 55;
            if (version >= 7) modules -= 36;
        }
        return modules / 8;
    }

    private static int capacity(int version) {
        return rawCodewords(version) - CHECK[version - 1] * BLOCKS[version - 1];
    }

    private static int put(byte[] out, int at, int value, int bits) {
        for (int i = bits - 1; i >= 0; i--, at++)
            out[at >>> 3] |= (byte) (((value >>> i) & 1) << (7 - (at & 7)));
        return at;
    }

    private static byte[] codewords(int version, byte[] data) {
        byte[] out = new byte[capacity(version)];
        int at = put(out, 0, 4, 4);
        at = put(out, at, data.length, lengthBits(version));
        for (byte one : data) at = put(out, at, one & 0xFF, 8);
        // The terminator is zeros, already there; then the two padding bytes in turn.
        int used = Math.min(out.length, (at + 4 + 7) / 8);
        for (int i = used, pad = 0xEC; i < out.length; i++, pad ^= 0xEC ^ 0x11) out[i] = (byte) pad;
        return out;
    }

    private static int multiply(int a, int b) {
        int product = 0;
        for (int i = 7; i >= 0; i--) {
            product = (product << 1) ^ ((product >>> 7) * 0x11D);
            product ^= ((b >>> i) & 1) * a;
        }
        return product;
    }

    /** The Reed-Solomon check codewords of one block. */
    private static byte[] check(byte[] block, int degree) {
        int[] divisor = new int[degree];
        divisor[degree - 1] = 1;
        for (int i = 0, root = 1; i < degree; i++, root = multiply(root, 2)) {
            for (int j = 0; j < degree; j++) {
                divisor[j] = multiply(divisor[j], root);
                if (j + 1 < degree) divisor[j] ^= divisor[j + 1];
            }
        }
        byte[] rest = new byte[degree];
        for (byte one : block) {
            int factor = (one ^ rest[0]) & 0xFF;
            System.arraycopy(rest, 1, rest, 0, degree - 1);
            rest[degree - 1] = 0;
            for (int i = 0; i < degree; i++) rest[i] ^= (byte) multiply(divisor[i], factor);
        }
        return rest;
    }

    private static byte[] interleave(int version, byte[] data) {
        int blocks = BLOCKS[version - 1], degree = CHECK[version - 1], raw = rawCodewords(version);
        int shorter = blocks - raw % blocks, shortData = raw / blocks - degree;
        byte[][] parts = new byte[blocks][], checks = new byte[blocks][];
        for (int i = 0, from = 0; i < blocks; i++) {
            int size = shortData + (i < shorter ? 0 : 1);
            parts[i] = java.util.Arrays.copyOfRange(data, from, from + size);
            checks[i] = check(parts[i], degree);
            from += size;
        }
        byte[] out = new byte[raw];
        int at = 0;
        for (int i = 0; i <= shortData; i++)
            for (byte[] part : parts) if (i < part.length) out[at++] = part[i];
        for (int i = 0; i < degree; i++) for (byte[] part : checks) out[at++] = part[i];
        return out;
    }

    private static final class Grid {
        final int version, size;
        final boolean[][] dark, fixed;

        Grid(int version) {
            this.version = version;
            size = version * 4 + 17;
            dark = new boolean[size][size];
            fixed = new boolean[size][size];
            for (int i = 0; i < size; i++) {
                set(6, i, i % 2 == 0);
                set(i, 6, i % 2 == 0);
            }
            finder(3, 3);
            finder(size - 4, 3);
            finder(3, size - 4);
            alignments();
            format(0);
            versionBlocks();
        }

        /** Column, row. */
        private void set(int x, int y, boolean on) {
            dark[y][x] = on;
            fixed[y][x] = true;
        }

        private void finder(int x, int y) {
            for (int dy = -4; dy <= 4; dy++) {
                for (int dx = -4; dx <= 4; dx++) {
                    int ring = Math.max(Math.abs(dx), Math.abs(dy)), at = x + dx, row = y + dy;
                    if (at >= 0 && at < size && row >= 0 && row < size) set(at, row, ring != 2 && ring != 4);
                }
            }
        }

        private void alignments() {
            if (version == 1) return;
            int count = version / 7 + 2;
            int step = version == 32 ? 26 : (version * 4 + count * 2 + 1) / (count * 2 - 2) * 2;
            int[] at = new int[count];
            at[0] = 6;
            for (int i = count - 1, position = size - 7; i >= 1; i--, position -= step) at[i] = position;
            for (int i = 0; i < count; i++) {
                for (int j = 0; j < count; j++) {
                    if (i == 0 && j == 0 || i == 0 && j == count - 1 || i == count - 1 && j == 0) continue;
                    for (int dy = -2; dy <= 2; dy++)
                        for (int dx = -2; dx <= 2; dx++)
                            set(at[i] + dx, at[j] + dy, Math.max(Math.abs(dx), Math.abs(dy)) != 1);
                }
            }
        }

        /** The two copies of the level (M is 00) and mask. */
        private void format(int mask) {
            int rest = mask;
            for (int i = 0; i < 10; i++) rest = (rest << 1) ^ ((rest >>> 9) * 0x537);
            int bits = ((mask << 10) | rest) ^ 0x5412;
            for (int i = 0; i <= 5; i++) set(8, i, bit(bits, i));
            set(8, 7, bit(bits, 6));
            set(8, 8, bit(bits, 7));
            set(7, 8, bit(bits, 8));
            for (int i = 9; i < 15; i++) set(14 - i, 8, bit(bits, i));
            for (int i = 0; i < 8; i++) set(size - 1 - i, 8, bit(bits, i));
            for (int i = 8; i < 15; i++) set(8, size - 15 + i, bit(bits, i));
            set(8, size - 8, true);
        }

        private void versionBlocks() {
            if (version < 7) return;
            int rest = version;
            for (int i = 0; i < 12; i++) rest = (rest << 1) ^ ((rest >>> 11) * 0x1F25);
            int bits = (version << 12) | rest;
            for (int i = 0; i < 18; i++) {
                int a = size - 11 + i % 3, b = i / 3;
                set(a, b, bit(bits, i));
                set(b, a, bit(bits, i));
            }
        }

        private static boolean bit(int value, int at) { return ((value >>> at) & 1) != 0; }

        /** Two columns at a time from the right, up and down in turn. */
        void place(byte[] data) {
            int at = 0;
            for (int right = size - 1; right >= 1; right -= 2) {
                if (right == 6) right = 5;
                for (int step = 0; step < size; step++) {
                    for (int side = 0; side < 2; side++) {
                        int x = right - side;
                        int y = ((right + 1) & 2) == 0 ? size - 1 - step : step;
                        if (!fixed[y][x] && at < data.length * 8) {
                            dark[y][x] = bit(data[at >>> 3] & 0xFF, 7 - (at & 7));
                            at++;
                        }
                    }
                }
            }
        }

        private static boolean inverts(int mask, int x, int y) {
            switch (mask) {
                case 0: return (x + y) % 2 == 0;
                case 1: return y % 2 == 0;
                case 2: return x % 3 == 0;
                case 3: return (x + y) % 3 == 0;
                case 4: return (x / 3 + y / 2) % 2 == 0;
                case 5: return x * y % 2 + x * y % 3 == 0;
                case 6: return (x * y % 2 + x * y % 3) % 2 == 0;
                default: return ((x + y) % 2 + x * y % 3) % 2 == 0;
            }
        }

        private void invert(int mask) {
            for (int y = 0; y < size; y++)
                for (int x = 0; x < size; x++)
                    if (!fixed[y][x]) dark[y][x] ^= inverts(mask, x, y);
        }

        /** The mask a camera finds easiest, by the standard's penalty rules. */
        boolean[][] masked() {
            int best = 0, least = Integer.MAX_VALUE;
            for (int mask = 0; mask < 8; mask++) {
                invert(mask);
                format(mask);
                int penalty = penalty();
                if (penalty < least) {
                    least = penalty;
                    best = mask;
                }
                invert(mask);
            }
            invert(best);
            format(best);
            return dark;
        }

        private int penalty() {
            int total = 0, on = 0;
            for (int turned = 0; turned < 2; turned++) {
                for (int i = 0; i < size; i++) {
                    int run = 0, window = 0;
                    boolean last = false;
                    for (int j = 0; j < size; j++) {
                        boolean module = turned == 0 ? dark[i][j] : dark[j][i];
                        run = j > 0 && module == last ? run + 1 : 1;
                        last = module;
                        if (run == 5) total += 3;
                        else if (run > 5) total++;
                        window = ((window << 1) | (module ? 1 : 0)) & 0x7FF;
                        if (j >= 10 && (window == 0x5D0 || window == 0x05D)) total += 40;
                    }
                }
            }
            for (int y = 0; y < size; y++) {
                for (int x = 0; x < size; x++) {
                    if (dark[y][x]) on++;
                    if (x > 0 && y > 0 && dark[y][x] == dark[y - 1][x] && dark[y][x] == dark[y][x - 1]
                            && dark[y][x] == dark[y - 1][x - 1]) total += 3;
                }
            }
            return total + Math.abs(on * 20 - size * size * 10) / (size * size) * 10;
        }
    }
}
