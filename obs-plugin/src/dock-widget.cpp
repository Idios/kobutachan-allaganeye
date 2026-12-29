#include "dock-widget.hpp"

#include <obs-frontend-api.h>

#include <QCheckBox>
#include <QComboBox>
#include <QDesktopServices>
#include <QFileDialog>
#include <QFileInfo>
#include <QFont>
#include <QFormLayout>
#include <QFrame>
#include <QGroupBox>
#include <QHBoxLayout>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLabel>
#include <QLineEdit>
#include <QProgressBar>
#include <QPushButton>
#include <QScrollArea>
#include <QSignalBlocker>
#include <QSpinBox>
#include <QStringList>
#include <QTimer>
#include <QUrl>
#include <QVBoxLayout>

namespace {
QString takeCoreString(char *ptr) {
  if (!ptr) {
    return {};
  }
  QString result = QString::fromUtf8(ptr);
  ae_obs_free_string(ptr);
  return result;
}

QString phaseLabelJa(const QString &phase, const QString &status) {
  if (status == QStringLiteral("pending_deferred")) {
    return QStringLiteral("録画終了待ち");
  }
  if (status == QStringLiteral("cancelled")) {
    return QStringLiteral("中断済み");
  }
  if (status == QStringLiteral("completed")) {
    return QStringLiteral("完了");
  }
  if (status == QStringLiteral("failed")) {
    return QStringLiteral("失敗");
  }
  if (phase == QStringLiteral("detecting")) {
    return QStringLiteral("試合検知中");
  }
  if (phase == QStringLiteral("exporting")) {
    return QStringLiteral("試合分割中");
  }
  if (phase == QStringLiteral("minimap")) {
    return QStringLiteral("ミニマップ処理中");
  }
  if (phase == QStringLiteral("clips")) {
    return QStringLiteral("ハイライト作成中");
  }
  return QStringLiteral("待機中");
}

QString buildIntegrityWarning(const QJsonObject &errObj) {
  const QString manifestErr = errObj.value(QStringLiteral("manifestError")).toString();
  const auto missingCount = errObj.value(QStringLiteral("missing")).toArray().size();
  const auto mismatchCount = errObj.value(QStringLiteral("sizeMismatch")).toArray().size();
  const QString logPath = errObj.value(QStringLiteral("logPath")).toString();
  QStringList parts;
  if (!manifestErr.isEmpty()) {
    parts.append(manifestErr);
  }
  if (missingCount > 0 || mismatchCount > 0) {
    parts.append(
        QStringLiteral("欠損 %1 件 / サイズ不一致 %2 件").arg(missingCount).arg(mismatchCount));
  }
  if (parts.isEmpty()) {
    return {};
  }
  QString msg = QStringLiteral("整合性エラー: %1").arg(parts.join(QStringLiteral(" / ")));
  if (!logPath.isEmpty()) {
    msg += QStringLiteral("（ログ: %1）").arg(logPath);
  }
  return msg;
}
} // namespace

AllaganEyeDock::AllaganEyeDock(AeObsHandle *handle, QWidget *parent)
    : QWidget(parent), handle_(handle) {
  buildUi();
  refreshTimer_ = new QTimer(this);
  connect(refreshTimer_, &QTimer::timeout, this, &AllaganEyeDock::onRefreshTick);
  refreshTimer_->start(500);
  onRefreshTick();
}

AllaganEyeDock::~AllaganEyeDock() {
  detachHandle();
}

void AllaganEyeDock::detachHandle() {
  if (refreshTimer_) {
    refreshTimer_->stop();
  }
  handle_ = nullptr;
}

void AllaganEyeDock::buildUi() {
  auto *root = new QVBoxLayout(this);
  root->setContentsMargins(8, 8, 8, 8);
  root->setSpacing(6);

  auto *header = new QHBoxLayout();
  auto *title = new QLabel(QStringLiteral("Allagan Eye"), this);
  QFont titleFont = title->font();
  titleFont.setBold(true);
  title->setFont(titleFont);
  settingsToggleBtn_ = new QPushButton(QStringLiteral("設定"), this);
  settingsToggleBtn_->setCheckable(true);
  connect(settingsToggleBtn_, &QPushButton::clicked, this, &AllaganEyeDock::onToggleSettings);
  header->addWidget(title);
  header->addStretch(1);
  header->addWidget(settingsToggleBtn_);
  root->addLayout(header);

  bundleWarningLabel_ = new QLabel(this);
  bundleWarningLabel_->setWordWrap(true);
  bundleWarningLabel_->setVisible(false);
  bundleWarningLabel_->setStyleSheet(QStringLiteral("color: #d97706; font-size: 11px;"));
  root->addWidget(bundleWarningLabel_);

  actionErrorLabel_ = new QLabel(this);
  actionErrorLabel_->setWordWrap(true);
  actionErrorLabel_->setVisible(false);
  actionErrorLabel_->setStyleSheet(QStringLiteral("color: #dc2626; font-size: 11px;"));
  root->addWidget(actionErrorLabel_);

  settingsBox_ = new QGroupBox(QStringLiteral("設定"), this);
  settingsBox_->setVisible(false);
  auto *form = new QFormLayout(settingsBox_);
  form->setSpacing(4);

  autoProcessCheck_ = new QCheckBox(QStringLiteral("録画停止後に自動で処理する"), settingsBox_);
  autoProcessCheck_->setChecked(true);
  connect(autoProcessCheck_, &QCheckBox::toggled, this, &AllaganEyeDock::onConfigChanged);
  form->addRow(autoProcessCheck_);

  codecCombo_ = new QComboBox(settingsBox_);
  codecCombo_->addItem(QStringLiteral("無劣化 copy（既定）"), QStringLiteral("copy"));
  codecCombo_->addItem(QStringLiteral("H.264 再エンコード"), QStringLiteral("h264"));
  connect(codecCombo_, &QComboBox::currentIndexChanged, this, &AllaganEyeDock::onConfigChanged);
  form->addRow(QStringLiteral("出力形式"), codecCombo_);

  auto *clipsRow = new QHBoxLayout();
  autoClipsCheck_ = new QCheckBox(QStringLiteral("上位クリップも作成"), settingsBox_);
  clipsTopSpin_ = new QSpinBox(settingsBox_);
  clipsTopSpin_->setRange(1, 50);
  clipsTopSpin_->setValue(3);
  clipsTopSpin_->setSuffix(QStringLiteral(" 件"));
  connect(autoClipsCheck_, &QCheckBox::toggled, this, &AllaganEyeDock::onConfigChanged);
  connect(clipsTopSpin_, &QSpinBox::valueChanged, this, &AllaganEyeDock::onConfigChanged);
  clipsRow->addWidget(autoClipsCheck_);
  clipsRow->addWidget(clipsTopSpin_);
  form->addRow(clipsRow);

  autoMinimapCheck_ = new QCheckBox(QStringLiteral("ミニマップも自動で切り抜く"), settingsBox_);
  connect(autoMinimapCheck_, &QCheckBox::toggled, this, &AllaganEyeDock::onConfigChanged);
  form->addRow(autoMinimapCheck_);

  modeCombo_ = new QComboBox(settingsBox_);
  modeCombo_->addItem(QStringLiteral("録画停止直後に開始（推奨・案3b）"), QStringLiteral("option3b"));
  modeCombo_->addItem(QStringLiteral("録画並行切り抜き（MKV 専用・案3）"), QStringLiteral("option3"));
  connect(modeCombo_, &QComboBox::currentIndexChanged, this, &AllaganEyeDock::onConfigChanged);
  form->addRow(QStringLiteral("実行タイミング"), modeCombo_);

  detectRouteCombo_ = new QComboBox(settingsBox_);
  detectRouteCombo_->addItem(QStringLiteral("標準（全画面）"), QStringLiteral("standard"));
  detectRouteCombo_->addItem(QStringLiteral("マスク録画"), QStringLiteral("masked"));
  detectRouteCombo_->addItem(QStringLiteral("配信レイアウト"), QStringLiteral("vtuber"));
  connect(detectRouteCombo_, &QComboBox::currentIndexChanged, this, &AllaganEyeDock::onConfigChanged);
  form->addRow(QStringLiteral("検知経路"), detectRouteCombo_);

  addChaptersCheck_ =
      new QCheckBox(QStringLiteral("Hybrid MP4 に暫定チャプターを打刻する"), settingsBox_);
  connect(addChaptersCheck_, &QCheckBox::toggled, this, &AllaganEyeDock::onConfigChanged);
  form->addRow(addChaptersCheck_);

  auto *outRow = new QHBoxLayout();
  outputDirEdit_ = new QLineEdit(settingsBox_);
  outputDirEdit_->setPlaceholderText(QStringLiteral("空欄: 録画と同じフォルダ"));
  outputDirBrowseBtn_ = new QPushButton(QStringLiteral("参照..."), settingsBox_);
  connect(outputDirEdit_, &QLineEdit::editingFinished, this, &AllaganEyeDock::onConfigChanged);
  connect(outputDirBrowseBtn_, &QPushButton::clicked, this, &AllaganEyeDock::onBrowseOutputDir);
  outRow->addWidget(outputDirEdit_, 1);
  outRow->addWidget(outputDirBrowseBtn_);
  form->addRow(QStringLiteral("出力先"), outRow);

  root->addWidget(settingsBox_);

  auto *statusFrame = new QFrame(this);
  statusFrame->setFrameShape(QFrame::StyledPanel);
  auto *statusLayout = new QVBoxLayout(statusFrame);
  statusLayout->setContentsMargins(8, 6, 8, 6);
  statusBadgeLabel_ = new QLabel(QStringLiteral("○ 待機中"), statusFrame);
  statusDetailLabel_ =
      new QLabel(QStringLiteral("検知済み: 0 試合 / チャネル drop: 0 / 直近 OBS drop: 0"), statusFrame);
  statusDetailLabel_->setWordWrap(true);
  fallbackNoticeLabel_ = new QLabel(statusFrame);
  fallbackNoticeLabel_->setWordWrap(true);
  fallbackNoticeLabel_->setVisible(false);
  fallbackNoticeLabel_->setStyleSheet(QStringLiteral("color: #d97706; font-size: 11px;"));
  statusLayout->addWidget(statusBadgeLabel_);
  statusLayout->addWidget(statusDetailLabel_);
  statusLayout->addWidget(fallbackNoticeLabel_);
  root->addWidget(statusFrame);

  auto *queueTitle = new QLabel(QStringLiteral("最近の処理 / キュー"), this);
  root->addWidget(queueTitle);

  auto *scroll = new QScrollArea(this);
  scroll->setWidgetResizable(true);
  scroll->setMinimumHeight(110);
  jobsContainer_ = new QWidget(scroll);
  jobsLayout_ = new QVBoxLayout(jobsContainer_);
  jobsLayout_->setContentsMargins(4, 4, 4, 4);
  jobsLayout_->setSpacing(4);
  jobsLayout_->addStretch(1);
  scroll->setWidget(jobsContainer_);
  root->addWidget(scroll, 1);

  auto *manualBtn = new QPushButton(QStringLiteral("過去の録画ファイルを処理..."), this);
  connect(manualBtn, &QPushButton::clicked, this, &AllaganEyeDock::onProcessPastFile);
  root->addWidget(manualBtn);
}

void AllaganEyeDock::showActionError(const QString &message) {
  actionErrorLabel_->setText(message);
  actionErrorLabel_->setVisible(true);
}

void AllaganEyeDock::clearActionError() {
  actionErrorLabel_->clear();
  actionErrorLabel_->setVisible(false);
}

void AllaganEyeDock::onToggleSettings() {
  settingsBox_->setVisible(settingsToggleBtn_->isChecked());
}

void AllaganEyeDock::onBrowseOutputDir() {
  const QString dir = QFileDialog::getExistingDirectory(this, QStringLiteral("出力先フォルダを選択"));
  if (!dir.isEmpty()) {
    outputDirEdit_->setText(dir);
    onConfigChanged();
  }
}

void AllaganEyeDock::onConfigChanged() {
  pushConfigToCore();
}

void AllaganEyeDock::pushConfigToCore() {
  if (!handle_) {
    return;
  }
  QJsonObject obj;
  obj[QStringLiteral("auto_process")] = autoProcessCheck_->isChecked();
  obj[QStringLiteral("codec")] = codecCombo_->currentData().toString();
  obj[QStringLiteral("auto_clips")] = autoClipsCheck_->isChecked();
  obj[QStringLiteral("clips_top")] = clipsTopSpin_->value();
  obj[QStringLiteral("auto_minimap")] = autoMinimapCheck_->isChecked();
  obj[QStringLiteral("mode")] = modeCombo_->currentData().toString();
  obj[QStringLiteral("detect_route")] = detectRouteCombo_->currentData().toString();
  obj[QStringLiteral("add_chapters")] = addChaptersCheck_->isChecked();
  obj[QStringLiteral("output_dir")] = outputDirEdit_->text().trimmed();

  const QByteArray payload = QJsonDocument(obj).toJson(QJsonDocument::Compact);
  const QString respText = takeCoreString(ae_obs_set_config_json(handle_, payload.constData()));
  const QJsonDocument respDoc = QJsonDocument::fromJson(respText.toUtf8());
  const QJsonObject resp = respDoc.object();
  if (respDoc.isObject() && resp.value(QStringLiteral("ok")).toBool(false)) {
    clearActionError();
    lastConfigJson_ =
        QString::fromUtf8(QJsonDocument(resp.value(QStringLiteral("config")).toObject())
                              .toJson(QJsonDocument::Compact));
    return;
  }
  const QString err =
      resp.value(QStringLiteral("error")).toString(QStringLiteral("設定の保存に失敗しました"));
  showActionError(QStringLiteral("設定エラー: %1").arg(err));
}

void AllaganEyeDock::syncConfigControlsFromJson(const QString &jsonText) {
  if (jsonText.isEmpty() || jsonText == lastConfigJson_) {
    return;
  }
  const QJsonDocument doc = QJsonDocument::fromJson(jsonText.toUtf8());
  if (!doc.isObject()) {
    return;
  }
  lastConfigJson_ = jsonText;
  const QJsonObject obj = doc.object();

  const QSignalBlocker b1(autoProcessCheck_);
  const QSignalBlocker b2(codecCombo_);
  const QSignalBlocker b3(autoClipsCheck_);
  const QSignalBlocker b4(clipsTopSpin_);
  const QSignalBlocker b5(autoMinimapCheck_);
  const QSignalBlocker b6(modeCombo_);
  const QSignalBlocker b7(detectRouteCombo_);
  const QSignalBlocker b8(addChaptersCheck_);
  const QSignalBlocker b9(outputDirEdit_);

  autoProcessCheck_->setChecked(obj.value(QStringLiteral("auto_process")).toBool(true));
  const int codecIdx = codecCombo_->findData(obj.value(QStringLiteral("codec")).toString());
  if (codecIdx >= 0) codecCombo_->setCurrentIndex(codecIdx);
  autoClipsCheck_->setChecked(obj.value(QStringLiteral("auto_clips")).toBool(false));
  clipsTopSpin_->setValue(obj.value(QStringLiteral("clips_top")).toInt(3));
  autoMinimapCheck_->setChecked(obj.value(QStringLiteral("auto_minimap")).toBool(false));
  const int modeIdx = modeCombo_->findData(obj.value(QStringLiteral("mode")).toString());
  if (modeIdx >= 0) modeCombo_->setCurrentIndex(modeIdx);
  const int routeIdx =
      detectRouteCombo_->findData(obj.value(QStringLiteral("detect_route")).toString());
  if (routeIdx >= 0) detectRouteCombo_->setCurrentIndex(routeIdx);
  addChaptersCheck_->setChecked(obj.value(QStringLiteral("add_chapters")).toBool(false));
  if (!outputDirEdit_->hasFocus()) {
    outputDirEdit_->setText(obj.value(QStringLiteral("output_dir")).toString());
  }
}

void AllaganEyeDock::onProcessPastFile() {
  if (!handle_) {
    return;
  }
  const QString file = QFileDialog::getOpenFileName(
      this,
      QStringLiteral("録画ファイルを選択"),
      QString(),
      QStringLiteral("動画ファイル (*.mkv *.mp4 *.mov *.avi);;すべてのファイル (*.*)"));
  if (file.isEmpty()) {
    return;
  }
  const QByteArray utf8 = file.toUtf8();
  const QString respText = takeCoreString(ae_obs_process_file_json(handle_, utf8.constData()));
  const QJsonDocument respDoc = QJsonDocument::fromJson(respText.toUtf8());
  const QJsonObject resp = respDoc.object();
  if (respDoc.isObject() && resp.value(QStringLiteral("ok")).toBool(false)) {
    clearActionError();
    return;
  }
  const QString err = resp.value(QStringLiteral("error"))
                          .toString(QStringLiteral("ファイルを受け付けられませんでした"));
  showActionError(QStringLiteral("ファイル処理エラー: %1").arg(err));
}

void AllaganEyeDock::rebuildJobsList(const QJsonArray &jobs) {
  while (QLayoutItem *item = jobsLayout_->takeAt(0)) {
    if (QWidget *w = item->widget()) {
      w->deleteLater();
    }
    delete item;
  }

  if (jobs.isEmpty()) {
    auto *empty = new QLabel(QStringLiteral("履歴はまだありません"), jobsContainer_);
    empty->setStyleSheet(QStringLiteral("color: gray;"));
    jobsLayout_->addWidget(empty);
    jobsLayout_->addStretch(1);
    return;
  }

  for (qsizetype i = jobs.size() - 1; i >= 0; --i) {
    const QJsonObject job = jobs.at(i).toObject();
    const QString status = job.value(QStringLiteral("status")).toString();
    const QString phase = job.value(QStringLiteral("phase")).toString();
    const QString videoPath = job.value(QStringLiteral("video_path")).toString();
    const QString outDir = job.value(QStringLiteral("output_dir")).toString();
    const int pct = job.value(QStringLiteral("progress_pct")).toInt(0);
    const int matches = job.value(QStringLiteral("match_count")).toInt(0);
    const QString errorMsg = job.value(QStringLiteral("error")).toString();

    auto *card = new QFrame(jobsContainer_);
    card->setFrameShape(QFrame::StyledPanel);
    auto *cardLayout = new QVBoxLayout(card);
    cardLayout->setContentsMargins(6, 4, 6, 4);
    cardLayout->setSpacing(3);

    auto *nameLabel = new QLabel(QFileInfo(videoPath).fileName(), card);
    QFont bold = nameLabel->font();
    bold.setBold(true);
    nameLabel->setFont(bold);
    cardLayout->addWidget(nameLabel);

    QString detail = phaseLabelJa(phase, status);
    if (status == QStringLiteral("completed")) {
      detail = QStringLiteral("%1 試合を出力しました").arg(matches);
    } else if (status == QStringLiteral("failed") && !errorMsg.isEmpty()) {
      detail = QStringLiteral("失敗: %1").arg(errorMsg);
    }
    auto *detailLabel = new QLabel(detail, card);
    detailLabel->setWordWrap(true);
    cardLayout->addWidget(detailLabel);

    auto *btnRow = new QHBoxLayout();
    if (status == QStringLiteral("running") || status == QStringLiteral("pending_deferred")) {
      auto *bar = new QProgressBar(card);
      bar->setRange(0, 100);
      bar->setValue(pct);
      cardLayout->addWidget(bar);

      auto *cancelBtn = new QPushButton(QStringLiteral("中断"), card);
      connect(cancelBtn, &QPushButton::clicked, this, [this]() {
        if (handle_) {
          ae_obs_cancel_all(handle_);
        }
      });
      btnRow->addStretch(1);
      btnRow->addWidget(cancelBtn);
    } else {
      auto *openBtn = new QPushButton(QStringLiteral("フォルダを開く"), card);
      openBtn->setEnabled(!outDir.isEmpty());
      connect(openBtn, &QPushButton::clicked, this, [outDir]() {
        QDesktopServices::openUrl(QUrl::fromLocalFile(outDir));
      });
      btnRow->addStretch(1);
      btnRow->addWidget(openBtn);
    }
    cardLayout->addLayout(btnRow);
    jobsLayout_->addWidget(card);
  }
  jobsLayout_->addStretch(1);
}

void AllaganEyeDock::onRefreshTick() {
  if (!handle_) {
    return;
  }

  const QString stateText = takeCoreString(ae_obs_get_state_json(handle_));
  const QJsonDocument doc = QJsonDocument::fromJson(stateText.toUtf8());
  if (!doc.isObject()) {
    return;
  }
  const QJsonObject state = doc.object();
  const QJsonObject cfgObj = state.value(QStringLiteral("config")).toObject();

  const bool recording = state.value(QStringLiteral("recording_active")).toBool(false);
  const QString route =
      state.value(QStringLiteral("active_route"))
          .toString(cfgObj.value(QStringLiteral("detect_route"))
                        .toString(QStringLiteral("standard")));
  const int liveMatches = state.value(QStringLiteral("live_match_count")).toInt(0);
  const bool liveInFrontline = state.value(QStringLiteral("live_in_frontline")).toBool(false);
  const qint64 chDrops = state.value(QStringLiteral("frames_dropped_channel")).toInteger(0);
  const qint64 obsDrops = state.value(QStringLiteral("last_obs_frames_dropped")).toInteger(0);

  if (recording) {
    if (route != QStringLiteral("standard")) {
      statusBadgeLabel_->setText(QStringLiteral("● 録画中（停止後に全編検知）"));
      statusBadgeLabel_->setStyleSheet(QString());
    } else if (liveInFrontline) {
      statusBadgeLabel_->setText(QStringLiteral("● 録画中（フロントライン試合中）"));
      statusBadgeLabel_->setStyleSheet(QStringLiteral("color: #16a34a; font-weight: bold;"));
    } else {
      statusBadgeLabel_->setText(QStringLiteral("● 録画中（ライブ監視中）"));
      statusBadgeLabel_->setStyleSheet(QString());
    }
  } else {
    statusBadgeLabel_->setText(QStringLiteral("○ 待機中"));
    statusBadgeLabel_->setStyleSheet(QString());
  }
  statusDetailLabel_->setText(
      QStringLiteral("検知済み: %1 試合 / チャネル drop: %2 / 直近 OBS drop: %3")
          .arg(liveMatches)
          .arg(chDrops)
          .arg(obsDrops));

  const QString fallbackNotice = state.value(QStringLiteral("mode_fallback_notice")).toString();
  fallbackNoticeLabel_->setText(fallbackNotice);
  fallbackNoticeLabel_->setVisible(!fallbackNotice.isEmpty());

  QStringList warnings;
  const QJsonValue integrityVal = state.value(QStringLiteral("integrity_error"));
  if (integrityVal.isObject()) {
    const QString integrityMsg = buildIntegrityWarning(integrityVal.toObject());
    if (!integrityMsg.isEmpty()) {
      warnings.append(integrityMsg);
    }
  }
  const bool cliOk = state.value(QStringLiteral("bundled_allaganeye_found")).toBool(false);
  const bool ffOk = state.value(QStringLiteral("bundled_ffmpeg_found")).toBool(false);
  if (!cliOk || !ffOk) {
    warnings.append(
        QStringLiteral("同梱ツールが見つかりません（CLI: %1 / FFmpeg: %2）")
            .arg(cliOk ? QStringLiteral("OK") : QStringLiteral("不足"),
                 ffOk ? QStringLiteral("OK") : QStringLiteral("不足")));
  }
  if (!warnings.isEmpty()) {
    bundleWarningLabel_->setText(warnings.join(QStringLiteral("\n")));
    bundleWarningLabel_->setVisible(true);
  } else {
    bundleWarningLabel_->clear();
    bundleWarningLabel_->setVisible(false);
  }

  const QString cfgJson =
      QString::fromUtf8(QJsonDocument(cfgObj).toJson(QJsonDocument::Compact));
  syncConfigControlsFromJson(cfgJson);

  const QJsonArray jobs = state.value(QStringLiteral("jobs")).toArray();
  const QString jobsKey =
      QString::fromUtf8(QJsonDocument(jobs).toJson(QJsonDocument::Compact));
  if (jobsKey != lastJobsJson_) {
    lastJobsJson_ = jobsKey;
    rebuildJobsList(jobs);
  }

  if (recording) {
    const QString chJson = takeCoreString(ae_obs_take_pending_chapters_json(handle_));
    const QJsonDocument chDoc = QJsonDocument::fromJson(chJson.toUtf8());
    if (chDoc.isArray()) {
      for (const QJsonValue &item : chDoc.array()) {
        const QString name = item.toObject().value(QStringLiteral("name")).toString();
        if (!name.isEmpty()) {
          const QByteArray nameUtf8 = name.toUtf8();
          obs_frontend_recording_add_chapter(nameUtf8.constData());
        }
      }
    }
  }
}
