// The Rust half of Pigeon. See crates/messenger-ios/src/lib.rs.
#pragma once
#include <stddef.h>
#include <stdint.h>

char *_Nullable pigeon_ask(const uint8_t *_Nonnull question, size_t length);
void pigeon_free(char *_Nullable answer);
