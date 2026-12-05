#include "CAkisCurl.h"
#include <curl/curl.h>
#include <errno.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static pthread_once_t initialization = PTHREAD_ONCE_INIT;
static CURLcode initialization_code = CURLE_FAILED_INIT;

static void initialize_curl(void) {
    initialization_code = curl_global_init(CURL_GLOBAL_DEFAULT);
}

struct transfer {
    int fd;
    AkisHTTPProgress report;
    void *context;
    AkisHTTPResult result;
};

static size_t append_bytes(char *data, size_t size, size_t count, void *context) {
    struct transfer *transfer = context;
    size_t length = size * count;
    size_t written = 0;
    while (written < length) {
        ssize_t result = write(transfer->fd, data + written, length - written);
        if (result < 0 && errno == EINTR) continue;
        if (result <= 0) return 0;
        written += (size_t)result;
    }
    return written;
}

static int progress(void *reference, curl_off_t total, curl_off_t received, curl_off_t upload,
                    curl_off_t sent) {
    struct transfer *transfer = reference;
    return transfer->report(transfer->context, received, total) ? 0 : 1;
}

static void copy_header(char **output, const char *data, size_t length,
                        const char *prefix, size_t prefix_length) {
    if (length <= prefix_length || strncasecmp(data, prefix, prefix_length) != 0) return;
    data += prefix_length;
    length -= prefix_length;
    while (length > 0 && (*data == ' ' || *data == '\t')) {
        data++;
        length--;
    }
    while (length > 0 && memchr("\r\n \t", data[length - 1], 4) != NULL) length--;
    if (length == 0 || length > 8192) return;
    for (size_t index = 0; index < length; index++) {
        unsigned char byte = data[index];
        if (byte < 32 || byte == 127) return;
    }
    free(*output);
    *output = strndup(data, length);
}

static size_t receive_header(char *data, size_t size, size_t count, void *context) {
    struct transfer *transfer = context;
    size_t length = size * count;
    if (length >= 5 && memcmp(data, "HTTP/", 5) == 0) {
        // A redirect must not contribute headers to the final response.
        free(transfer->result.disposition);
        free(transfer->result.retry_after);
        transfer->result.disposition = NULL;
        transfer->result.retry_after = NULL;
    } else {
        copy_header(&transfer->result.disposition, data, length, "Content-Disposition:", 20);
        copy_header(&transfer->result.retry_after, data, length, "Retry-After:", 12);
    }
    return length;
}

static AkisHTTPOutcome outcome(CURLcode code) {
    switch (code) {
    case CURLE_OK: case CURLE_HTTP_RETURNED_ERROR: return AkisHTTPSuccess;
    case CURLE_ABORTED_BY_CALLBACK: return AkisHTTPCancelled;
    case CURLE_OPERATION_TIMEDOUT: return AkisHTTPTimeout;
    case CURLE_COULDNT_CONNECT: case CURLE_RECV_ERROR: return AkisHTTPConnection;
    case CURLE_COULDNT_RESOLVE_HOST: return AkisHTTPMissingHost;
    case CURLE_PARTIAL_FILE: return AkisHTTPPartial;
    case CURLE_WRITE_ERROR: return AkisHTTPLocalError;
    case CURLE_PEER_FAILED_VERIFICATION: case CURLE_SSL_CONNECT_ERROR:
    case CURLE_SSL_CERTPROBLEM: case CURLE_UNSUPPORTED_PROTOCOL:
    case CURLE_LOGIN_DENIED: case CURLE_TOO_MANY_REDIRECTS:
        return AkisHTTPUnsafeConnection;
    default: return AkisHTTPFailure;
    }
}

AkisHTTPResult akis_capped_get(const char *url, int fd, int64_t bytes_per_second,
                              AkisHTTPProgress report, void *context) {
    struct transfer transfer = { .fd = fd, .report = report, .context = context,
                                 .result = { .outcome = AkisHTTPFailure } };
    if (pthread_once(&initialization, initialize_curl) != 0 || initialization_code != CURLE_OK)
        return transfer.result;

    CURL *handle = curl_easy_init();
    if (handle == NULL) return transfer.result;
    long status = 0;
    char *final_url = NULL;

    // Every setting is required, including the redirect restrictions and the rate limit.
#define SET(option, value) if (curl_easy_setopt(handle, option, value) != CURLE_OK) goto finish
    SET(CURLOPT_URL, url);
    SET(CURLOPT_PROTOCOLS_STR, "https");
    SET(CURLOPT_REDIR_PROTOCOLS_STR, "https");
    SET(CURLOPT_DISALLOW_USERNAME_IN_URL, 1L);
    SET(CURLOPT_FOLLOWLOCATION, 1L);
    SET(CURLOPT_MAXREDIRS, 10L);
    SET(CURLOPT_NETRC, CURL_NETRC_IGNORED);
    SET(CURLOPT_PROXY, "");
    SET(CURLOPT_SSL_VERIFYPEER, 1L);
    SET(CURLOPT_SSL_VERIFYHOST, 2L);
    SET(CURLOPT_SSLVERSION, CURL_SSLVERSION_TLSv1_2);
    SET(CURLOPT_CONNECTTIMEOUT, 30L);
    SET(CURLOPT_LOW_SPEED_LIMIT, 1L);
    SET(CURLOPT_LOW_SPEED_TIME, 60L);
    SET(CURLOPT_NOSIGNAL, 1L);
    SET(CURLOPT_ACCEPT_ENCODING, "identity");
    SET(CURLOPT_USERAGENT, "Akis/0.7");
    SET(CURLOPT_BUFFERSIZE, 16384L);
    SET(CURLOPT_MAX_RECV_SPEED_LARGE, (curl_off_t)bytes_per_second);
    SET(CURLOPT_FAILONERROR, 1L);
    SET(CURLOPT_NOPROGRESS, 0L);
    SET(CURLOPT_XFERINFOFUNCTION, progress);
    SET(CURLOPT_XFERINFODATA, &transfer);
    SET(CURLOPT_HEADERFUNCTION, receive_header);
    SET(CURLOPT_HEADERDATA, &transfer);
    SET(CURLOPT_WRITEFUNCTION, append_bytes);
    SET(CURLOPT_WRITEDATA, &transfer);
#undef SET

    if (report(context, 0, 0)) {
        transfer.result.outcome = outcome(curl_easy_perform(handle));
        curl_easy_getinfo(handle, CURLINFO_RESPONSE_CODE, &status);
        curl_easy_getinfo(handle, CURLINFO_EFFECTIVE_URL, &final_url);
        transfer.result.status = (int)status;
        if (final_url != NULL) transfer.result.url = strdup(final_url);
    } else {
        transfer.result.outcome = AkisHTTPCancelled;
    }
finish:
    curl_easy_cleanup(handle);
    return transfer.result;
}

void akis_http_result_free(AkisHTTPResult result) {
    free(result.url);
    free(result.disposition);
    free(result.retry_after);
}
