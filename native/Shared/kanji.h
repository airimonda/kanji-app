// The Rust core, src/ffi.rs.
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct Core Core;
typedef struct {
    uint16_t status;
    bool changed;
    uint8_t *data;
    size_t len;
    char *mime;
} Reply;

Core *kanji_open(const char *path, const char *seed, Reply *error);
Reply kanji_request(const Core *core, const char *method, const char *path, const uint8_t *body, size_t len);
Reply kanji_sync(const Core *core, int32_t step, const uint8_t *message, size_t len);
size_t kanji_write_missing(const Core *core, int64_t limit);
void kanji_free(Reply reply);
