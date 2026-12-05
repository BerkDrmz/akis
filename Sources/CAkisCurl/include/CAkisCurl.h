#pragma once

#include <stdbool.h>
#include <stdint.h>

typedef bool (*AkisHTTPProgress)(void *context, int64_t received, int64_t total);

typedef enum {
    AkisHTTPSuccess,
    AkisHTTPCancelled,
    AkisHTTPTimeout,
    AkisHTTPConnection,
    AkisHTTPMissingHost,
    AkisHTTPPartial,
    AkisHTTPUnsafeConnection,
    AkisHTTPLocalError,
    AkisHTTPFailure,
} AkisHTTPOutcome;

typedef struct {
    AkisHTTPOutcome outcome;
    int status;
    char *url;
    char *disposition;
    char *retry_after;
} AkisHTTPResult;

AkisHTTPResult akis_capped_get(const char *url, int fd, int64_t bytes_per_second,
                              AkisHTTPProgress report, void *context);
void akis_http_result_free(AkisHTTPResult result);
