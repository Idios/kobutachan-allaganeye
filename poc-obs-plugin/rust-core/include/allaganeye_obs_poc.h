#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AePocHandle AePocHandle;

AePocHandle *ae_poc_create(const char *plugin_dir_utf8, const char *config_path_utf8);
void ae_poc_destroy(AePocHandle *handle);

bool ae_poc_set_config_json(AePocHandle *handle, const char *json_utf8);
char *ae_poc_get_config_json(AePocHandle *handle);
char *ae_poc_get_state_json(AePocHandle *handle);
char *ae_poc_get_metrics_json(AePocHandle *handle);

void ae_poc_on_recording_start(AePocHandle *handle, const char *recording_path_utf8);
void ae_poc_on_recording_stop(
    AePocHandle *handle,
    const char *recording_path_utf8,
    uint64_t frames_dropped,
    uint64_t total_frames
);

bool ae_poc_push_frame_y800(
    AePocHandle *handle,
    const uint8_t *plane_data,
    uint32_t width,
    uint32_t height,
    uint32_t linesize,
    uint64_t timestamp_ns,
    uint64_t callback_us
);

bool ae_poc_process_file(AePocHandle *handle, const char *video_path_utf8);
void ae_poc_cancel_all(AePocHandle *handle);

char *ae_poc_take_pending_chapters_json(AePocHandle *handle);
void ae_poc_free_string(char *s);

#ifdef __cplusplus
}
#endif
