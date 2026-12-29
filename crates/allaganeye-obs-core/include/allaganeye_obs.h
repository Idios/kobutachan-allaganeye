#pragma once

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AeObsHandle AeObsHandle;

AeObsHandle *ae_obs_create(const char *plugin_dir_utf8, const char *config_path_utf8);
void ae_obs_destroy(AeObsHandle *handle);

char *ae_obs_set_config_json(AeObsHandle *handle, const char *json_utf8);
char *ae_obs_get_config_json(AeObsHandle *handle);
char *ae_obs_get_state_json(AeObsHandle *handle);
char *ae_obs_get_metrics_json(AeObsHandle *handle);

void ae_obs_on_recording_start(AeObsHandle *handle, const char *recording_path_utf8);
void ae_obs_on_recording_stop(
    AeObsHandle *handle,
    const char *recording_path_utf8,
    uint64_t frames_dropped,
    uint64_t total_frames
);

bool ae_obs_push_frame_y800(
    AeObsHandle *handle,
    const uint8_t *plane_data,
    uint32_t width,
    uint32_t height,
    uint32_t linesize,
    uint64_t timestamp_ns
);
bool ae_obs_push_scorebar_rgba(
    AeObsHandle *handle,
    const uint8_t *plane_data,
    uint32_t width,
    uint32_t height,
    uint32_t linesize,
    uint64_t timestamp_ns
);
void ae_obs_record_callback_us(AeObsHandle *handle, uint64_t elapsed_us);

char *ae_obs_process_file_json(AeObsHandle *handle, const char *video_path_utf8);
void ae_obs_cancel_all(AeObsHandle *handle);

char *ae_obs_take_pending_chapters_json(AeObsHandle *handle);
void ae_obs_free_string(char *s);

#ifdef __cplusplus
}
#endif
