#pragma once
#include <stddef.h>
#include <stdint.h>

// The Rust core in crates/mobile. See its lib.rs for what each call promises.
typedef void (*sonora_callback)(void *_Nullable context, const char *_Nonnull json);

void sonora_start(sonora_callback _Nonnull callback, void *_Nullable context,
                  const char *_Nonnull music, const uint8_t *_Nullable master, size_t master_len);
void sonora_call(uint64_t id, const char *_Nonnull request);
