#include "pigeon.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv) {
    assert(argc == 2);
    const uint8_t pixels[] = {64, 32, 0, 128, 11, 22, 33, 255, 0, 0, 0, 0};
    uint8_t output[4096] = {0};
    assert(pigeon_sticker_webp(NULL, 12, 3, 1, true, output, sizeof output) == 0);
    assert(pigeon_sticker_webp(pixels, 12, 3, 1, true, NULL, sizeof output) == 0);
    assert(pigeon_sticker_webp(pixels, 11, 3, 1, true, output, sizeof output) == 0);
    assert(pigeon_sticker_webp(pixels, SIZE_MAX, 3, 1, true, output, sizeof output) == 0);
    assert(pigeon_sticker_webp(pixels, 12, UINT32_MAX, 1, true, output, sizeof output) == 0);
    assert(pigeon_sticker_webp(pixels, 12, 3, 481, true, output, sizeof output) == 0);
    assert(pigeon_sticker_webp(pixels, 12, 3, 1, true, output, 0) == 0);
    assert(pigeon_sticker_webp(pixels, 12, 3, 1, true, output, SIZE_MAX) == 0);
    assert(pigeon_sticker_webp(pixels, 12, 3, 1, true, output, PIGEON_STICKER_MAX_WEBP_BYTES + 1) == 0);
    uint8_t overlap[32] = {0};
    assert(pigeon_sticker_webp(overlap, 4, 1, 1, false, overlap + 1, 16) == 0);
    uint8_t guarded[] = {0xa5, 0xff, 0xff, 0xff, 0xa5};
    assert(pigeon_sticker_webp(pixels, 12, 3, 1, true, guarded + 1, 3) == 0);
    assert(guarded[0] == 0xa5 && guarded[1] == 0 && guarded[3] == 0 && guarded[4] == 0xa5);
    const uint8_t invalid[] = {1, 0, 0, 0};
    assert(pigeon_sticker_webp(invalid, 4, 1, 1, true, output, sizeof output) == 0);
    size_t written = pigeon_sticker_webp(pixels, sizeof pixels, 3, 1, true, output, sizeof output);
    assert(written > 20 && written <= sizeof output);
    assert(memcmp(output, "RIFF", 4) == 0 && memcmp(output + 8, "WEBPVP8L", 8) == 0);
    char path[4096];
    int length = snprintf(path, sizeof path, "%s/c-premultiplied.webp", argv[1]);
    assert(length >= 0 && (size_t)length < sizeof path);
    FILE *file = fopen(path, "wb");
    assert(file && fwrite(output, 1, written, file) == written && fclose(file) == 0);
    puts("Sticker C ABI: real WebP, invalid/over-limit buffers, overlap and write canaries passed");
    return 0;
}
