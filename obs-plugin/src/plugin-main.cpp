#include <obs-frontend-api.h>
#include <obs-module.h>
#include <obs-websocket-api.h>
#include <util/platform.h>

#include <QDir>
#include <QFileInfo>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPointer>
#include <QString>
#include <QWidget>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <limits>

#include "allaganeye_obs.h"
#include "dock-widget.hpp"

OBS_DECLARE_MODULE()
OBS_MODULE_AUTHOR("Idios")

MODULE_EXPORT const char *obs_module_name(void) {
  return "Allagan Eye";
}

MODULE_EXPORT const char *obs_module_description(void) {
  return "FF14 Frontline auto-split launcher plugin for OBS Studio 33+";
}

namespace {
AeObsHandle *g_handle = nullptr;
QPointer<AllaganEyeDock> g_dock;
obs_websocket_vendor g_vendor = nullptr;
std::atomic<bool> g_raw_cb_active{false};
std::atomic<bool> g_scorebar_cb_active{false};

QString takeCoreString(char *ptr) {
  if (!ptr) {
    return {};
  }
  QString s = QString::fromUtf8(ptr);
  ae_obs_free_string(ptr);
  return s;
}

bool writeJsonToObsData(obs_data_t *target, const char *json_utf8) {
  if (!target || !json_utf8 || !*json_utf8) {
    return false;
  }
  obs_data_t *parsed = obs_data_create_from_json(json_utf8);
  if (!parsed) {
    return false;
  }
  obs_data_apply(target, parsed);
  obs_data_release(parsed);
  return true;
}

void writeCoreJsonResponse(obs_data_t *response_data, char *raw) {
  if (response_data && !writeJsonToObsData(response_data, raw)) {
    obs_data_set_bool(response_data, "ok", false);
    obs_data_set_string(response_data, "error", "invalid core response");
  }
  ae_obs_free_string(raw);
}

void setVendorError(obs_data_t *response_data, const char *message) {
  if (!response_data) {
    return;
  }
  obs_data_set_bool(response_data, "ok", false);
  obs_data_set_string(response_data, "error", message);
}

void raw_video_callback(void *param, struct video_data *frame) {
  auto *handle = static_cast<AeObsHandle *>(param);
  if (!handle || !frame || !frame->data[0]) {
    return;
  }
  const auto t0 = std::chrono::steady_clock::now();
  ae_obs_push_frame_y800(handle, frame->data[0], 320, 180, frame->linesize[0], frame->timestamp);
  const auto t1 = std::chrono::steady_clock::now();
  const auto raw_us = std::chrono::duration_cast<std::chrono::microseconds>(t1 - t0).count();
  ae_obs_record_callback_us(handle, raw_us > 0 ? static_cast<uint64_t>(raw_us) : 0);
}

void raw_scorebar_callback(void *param, struct video_data *frame) {
  auto *handle = static_cast<AeObsHandle *>(param);
  if (!handle || !frame || !frame->data[0]) {
    return;
  }
  const auto t0 = std::chrono::steady_clock::now();
  ae_obs_push_scorebar_rgba(handle, frame->data[0], 1920, 45, frame->linesize[0], frame->timestamp);
  const auto t1 = std::chrono::steady_clock::now();
  const auto raw_us = std::chrono::duration_cast<std::chrono::microseconds>(t1 - t0).count();
  ae_obs_record_callback_us(handle, raw_us > 0 ? static_cast<uint64_t>(raw_us) : 0);
}

void detach_raw_video_callback() {
  if (g_raw_cb_active.exchange(false)) {
    obs_remove_raw_video_callback(raw_video_callback, g_handle);
  }
  if (g_scorebar_cb_active.exchange(false)) {
    obs_remove_raw_video_callback(raw_scorebar_callback, g_handle);
  }
}

void maybe_attach_raw_video_callback() {
  if (!g_handle) {
    return;
  }
  const QString stateText = takeCoreString(ae_obs_get_state_json(g_handle));
  const QJsonObject state = QJsonDocument::fromJson(stateText.toUtf8()).object();
  QString route = state.value(QStringLiteral("active_route")).toString();
  if (route.isEmpty()) {
    const QString cfgText = takeCoreString(ae_obs_get_config_json(g_handle));
    const QJsonObject cfg = QJsonDocument::fromJson(cfgText.toUtf8()).object();
    route = cfg.value(QStringLiteral("detect_route")).toString(QStringLiteral("standard"));
  }

  if (route != QStringLiteral("standard")) {
    return;
  }

  obs_video_info ovi{};
  uint32_t sb_divisor = 30;
  uint32_t y800_divisor = 8;
  if (obs_get_video_info(&ovi) && ovi.fps_den > 0 && ovi.fps_num > 0) {
    const double fps = static_cast<double>(ovi.fps_num) / static_cast<double>(ovi.fps_den);
    const long long max_div = static_cast<long long>(std::numeric_limits<uint32_t>::max());
    sb_divisor = static_cast<uint32_t>(std::clamp<long long>(std::llround(fps), 1LL, max_div));
    y800_divisor =
        static_cast<uint32_t>(std::clamp<long long>(std::llround(fps / 4.0), 1LL, max_div));
  }

  video_scale_info conv{};
  conv.format = VIDEO_FORMAT_Y800;
  conv.width = 320;
  conv.height = 180;
  conv.range = VIDEO_RANGE_FULL;
  conv.colorspace = VIDEO_CS_DEFAULT;

  if (!g_raw_cb_active.exchange(true)) {
    obs_add_raw_video_callback2(&conv, y800_divisor, raw_video_callback, g_handle);
    blog(LOG_INFO, "[allaganeye-obs] attached raw video callback (320x180 Y800, divisor=%u)",
         y800_divisor);
  }

  video_scale_info sb_conv{};
  sb_conv.format = VIDEO_FORMAT_RGBA;
  sb_conv.width = 1920;
  sb_conv.height = 1080;
  sb_conv.range = VIDEO_RANGE_FULL;
  sb_conv.colorspace = VIDEO_CS_DEFAULT;

  if (!g_scorebar_cb_active.exchange(true)) {
    obs_add_raw_video_callback2(&sb_conv, sb_divisor, raw_scorebar_callback, g_handle);
    blog(LOG_INFO,
         "[allaganeye-obs] attached scorebar video callback (1920x45 RGBA strip, divisor=%u)",
         sb_divisor);
  }
}

QString currentRecordingPathFromOutput() {
  obs_output_t *out = obs_frontend_get_recording_output();
  if (!out) {
    return {};
  }
  QString result;
  obs_data_t *settings = obs_output_get_settings(out);
  if (settings) {
    const char *p = obs_data_get_string(settings, "path");
    if (p && *p) {
      result = QString::fromUtf8(p);
    } else {
      const char *url = obs_data_get_string(settings, "url");
      if (url && *url) {
        result = QString::fromUtf8(url);
      }
    }
    obs_data_release(settings);
  }
  obs_output_release(out);
  return result;
}

void on_frontend_event(enum obs_frontend_event event, void * /*private_data*/) {
  if (!g_handle) {
    return;
  }

  switch (event) {
  case OBS_FRONTEND_EVENT_RECORDING_STARTED: {
    const QString path = currentRecordingPathFromOutput();
    const QByteArray pathUtf8 = path.toUtf8();
    ae_obs_on_recording_start(g_handle, pathUtf8.constData());
    maybe_attach_raw_video_callback();
    blog(LOG_INFO, "[allaganeye-obs] recording started: %s", pathUtf8.constData());
    break;
  }
  case OBS_FRONTEND_EVENT_RECORDING_STOPPED: {
    const QString preStopState = takeCoreString(ae_obs_get_state_json(g_handle));
    const QJsonObject preObj = QJsonDocument::fromJson(preStopState.toUtf8()).object();
    const bool hadScorebarCb = g_scorebar_cb_active.load();
    detach_raw_video_callback();
    if (hadScorebarCb &&
        preObj.value(QStringLiteral("active_route")).toString() == QStringLiteral("standard") &&
        preObj.value(QStringLiteral("frames_received")).toInteger(0) >= 12 &&
        preObj.value(QStringLiteral("live_scorebar_frames")).toInteger(0) == 0) {
      blog(LOG_WARNING,
           "[allaganeye-obs] scorebar callback received 0 frames during standard recording; "
           "falling back to post-recording detection");
    }

    uint64_t dropped = 0;
    uint64_t total = 0;
    if (obs_output_t *out = obs_frontend_get_recording_output()) {
      const int d = obs_output_get_frames_dropped(out);
      const int t = obs_output_get_total_frames(out);
      dropped = d > 0 ? static_cast<uint64_t>(d) : 0;
      total = t > 0 ? static_cast<uint64_t>(t) : 0;
      obs_output_release(out);
    }

    char *last = obs_frontend_get_last_recording();
    const char *finalPath = last ? last : "";
    ae_obs_on_recording_stop(g_handle, finalPath, dropped, total);
    blog(LOG_INFO, "[allaganeye-obs] recording stopped: %s (dropped=%llu total=%llu)", finalPath,
         static_cast<unsigned long long>(dropped), static_cast<unsigned long long>(total));
    if (last) {
      bfree(last);
    }
    break;
  }
  case OBS_FRONTEND_EVENT_EXIT: {
    detach_raw_video_callback();
    if (g_dock) {
      g_dock->detachHandle();
      g_dock = nullptr;
    }
    ae_obs_cancel_all(g_handle);
    break;
  }
  default:
    break;
  }
}

void ws_get_state(obs_data_t * /*request_data*/, obs_data_t *response_data, void * /*priv_data*/) {
  if (!g_handle) {
    setVendorError(response_data, "not initialized");
    return;
  }
  writeCoreJsonResponse(response_data, ae_obs_get_state_json(g_handle));
}

void ws_get_metrics(obs_data_t * /*request_data*/, obs_data_t *response_data,
                    void * /*priv_data*/) {
  if (!g_handle) {
    setVendorError(response_data, "not initialized");
    return;
  }
  writeCoreJsonResponse(response_data, ae_obs_get_metrics_json(g_handle));
}

void ws_set_config(obs_data_t *request_data, obs_data_t *response_data, void * /*priv_data*/) {
  if (!g_handle || !request_data) {
    setVendorError(response_data, "invalid request");
    return;
  }
  const char *json = obs_data_get_json(request_data);
  writeCoreJsonResponse(response_data, ae_obs_set_config_json(g_handle, json));
}

void ws_process_file(obs_data_t *request_data, obs_data_t *response_data, void * /*priv_data*/) {
  if (!g_handle || !request_data) {
    setVendorError(response_data, "invalid request");
    return;
  }
  const char *path = obs_data_get_string(request_data, "path");
  writeCoreJsonResponse(response_data, ae_obs_process_file_json(g_handle, path));
}

void ws_cancel_all(obs_data_t * /*request_data*/, obs_data_t *response_data, void * /*priv_data*/) {
  if (!g_handle) {
    setVendorError(response_data, "not initialized");
    return;
  }
  ae_obs_cancel_all(g_handle);
  if (response_data) {
    obs_data_set_bool(response_data, "ok", true);
  }
}
} // namespace

bool obs_module_load(void) {
  const char *binPath = obs_get_module_binary_path(obs_current_module());
  QString pluginDir;
  if (binPath && *binPath) {
    pluginDir = QFileInfo(QString::fromUtf8(binPath)).absolutePath();
  }
  if (pluginDir.isEmpty()) {
    pluginDir = QStringLiteral(".");
  }

  QString configPath;
  if (char *cfgRaw = obs_module_config_path("config.json")) {
    configPath = QString::fromUtf8(cfgRaw);
    bfree(cfgRaw);
    const QString parentDir = QFileInfo(configPath).absolutePath();
    QDir().mkpath(parentDir);
  }

  const QByteArray pluginDirUtf8 = pluginDir.toUtf8();
  const QByteArray configPathUtf8 = configPath.toUtf8();
  g_handle = ae_obs_create(pluginDirUtf8.constData(),
                           configPath.isEmpty() ? nullptr : configPathUtf8.constData());
  if (!g_handle) {
    blog(LOG_ERROR, "[allaganeye-obs] failed to initialize Rust core");
    return false;
  }

  auto *mainWindow = static_cast<QWidget *>(obs_frontend_get_main_window());
  auto *dock = new AllaganEyeDock(g_handle, mainWindow);
  if (!obs_frontend_add_dock_by_id("allaganeye_obs_dock", "Allagan Eye", dock)) {
    blog(LOG_WARNING, "[allaganeye-obs] obs_frontend_add_dock_by_id returned false");
    delete dock;
  } else {
    g_dock = dock;
  }

  obs_frontend_add_event_callback(on_frontend_event, nullptr);
  blog(LOG_INFO, "[allaganeye-obs] loaded (plugin_dir=%s)", pluginDirUtf8.constData());
  return true;
}

void obs_module_post_load(void) {
  g_vendor = obs_websocket_register_vendor("allaganeye");
  if (!g_vendor) {
    blog(LOG_WARNING, "[allaganeye-obs] obs-websocket vendor registration unavailable");
    return;
  }
  obs_websocket_vendor_register_request(g_vendor, "get_state", ws_get_state, nullptr);
  obs_websocket_vendor_register_request(g_vendor, "set_config", ws_set_config, nullptr);
  obs_websocket_vendor_register_request(g_vendor, "process_file", ws_process_file, nullptr);
  obs_websocket_vendor_register_request(g_vendor, "cancel_all", ws_cancel_all, nullptr);
  obs_websocket_vendor_register_request(g_vendor, "get_metrics", ws_get_metrics, nullptr);
  blog(LOG_INFO, "[allaganeye-obs] registered obs-websocket vendor 'allaganeye'");
}

void obs_module_unload(void) {
  detach_raw_video_callback();
  obs_frontend_remove_event_callback(on_frontend_event, nullptr);
  if (g_vendor) {
    obs_websocket_vendor_unregister_request(g_vendor, "get_state");
    obs_websocket_vendor_unregister_request(g_vendor, "set_config");
    obs_websocket_vendor_unregister_request(g_vendor, "process_file");
    obs_websocket_vendor_unregister_request(g_vendor, "cancel_all");
    obs_websocket_vendor_unregister_request(g_vendor, "get_metrics");
    g_vendor = nullptr;
  }
  if (g_dock) {
    g_dock->detachHandle();
    g_dock = nullptr;
  }
  if (g_handle) {
    ae_obs_destroy(g_handle);
    g_handle = nullptr;
  }
}
