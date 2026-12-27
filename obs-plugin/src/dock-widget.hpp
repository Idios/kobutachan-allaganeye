#pragma once

#include <QString>
#include <QWidget>

#include "allaganeye_obs.h"

class QCheckBox;
class QComboBox;
class QGroupBox;
class QJsonArray;
class QLabel;
class QLineEdit;
class QPushButton;
class QSpinBox;
class QTimer;
class QVBoxLayout;

class AllaganEyeDock : public QWidget {
  Q_OBJECT

public:
  explicit AllaganEyeDock(AeObsHandle *handle, QWidget *parent = nullptr);
  ~AllaganEyeDock() override;

  void detachHandle();

private slots:
  void onToggleSettings();
  void onConfigChanged();
  void onBrowseOutputDir();
  void onProcessPastFile();
  void onRefreshTick();

private:
  void buildUi();
  void pushConfigToCore();
  void showActionError(const QString &message);
  void clearActionError();
  void syncConfigControlsFromJson(const QString &jsonText);
  void rebuildJobsList(const QJsonArray &jobs);

  AeObsHandle *handle_ = nullptr;
  QTimer *refreshTimer_ = nullptr;
  QString lastConfigJson_;
  QString lastJobsJson_;

  QPushButton *settingsToggleBtn_ = nullptr;
  QGroupBox *settingsBox_ = nullptr;
  QCheckBox *autoProcessCheck_ = nullptr;
  QComboBox *codecCombo_ = nullptr;
  QCheckBox *autoClipsCheck_ = nullptr;
  QSpinBox *clipsTopSpin_ = nullptr;
  QCheckBox *autoMinimapCheck_ = nullptr;
  QComboBox *modeCombo_ = nullptr;
  QComboBox *detectRouteCombo_ = nullptr;
  QCheckBox *addChaptersCheck_ = nullptr;
  QLineEdit *outputDirEdit_ = nullptr;
  QPushButton *outputDirBrowseBtn_ = nullptr;

  QLabel *statusBadgeLabel_ = nullptr;
  QLabel *statusDetailLabel_ = nullptr;
  QLabel *fallbackNoticeLabel_ = nullptr;
  QLabel *bundleWarningLabel_ = nullptr;
  QLabel *actionErrorLabel_ = nullptr;

  QWidget *jobsContainer_ = nullptr;
  QVBoxLayout *jobsLayout_ = nullptr;
};
