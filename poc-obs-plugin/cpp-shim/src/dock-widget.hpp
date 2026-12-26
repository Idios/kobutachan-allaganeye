#pragma once

#include <QString>
#include <QWidget>

#include "allaganeye_obs_poc.h"

class QCheckBox;
class QComboBox;
class QGroupBox;
class QLabel;
class QLineEdit;
class QPushButton;
class QSpinBox;
class QTimer;
class QVBoxLayout;

class AllaganEyeDock : public QWidget {
  Q_OBJECT

public:
  explicit AllaganEyeDock(AePocHandle *handle, QWidget *parent = nullptr);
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
  void syncConfigControlsFromJson(const QString &jsonText);
  void rebuildJobsList(const class QJsonArray &jobs);

  AePocHandle *handle_ = nullptr;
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
  QLineEdit *outputDirEdit_ = nullptr;
  QPushButton *outputDirBrowseBtn_ = nullptr;

  QLabel *statusBadgeLabel_ = nullptr;
  QLabel *statusDetailLabel_ = nullptr;
  QLabel *bundleWarningLabel_ = nullptr;

  QWidget *jobsContainer_ = nullptr;
  QVBoxLayout *jobsLayout_ = nullptr;
};
