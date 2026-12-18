#!/usr/bin/python
"""Panel desktop for Linux. No elevated UI or network operations on the GUI thread."""
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from PySide6.QtCore import Qt, QProcess, QTimer, QSize, QLockFile, QStandardPaths
from PySide6.QtGui import QFontDatabase, QIcon, QPainter, QColor, QPen, QFont
from PySide6.QtWidgets import (
    QApplication, QCheckBox, QComboBox, QDialog, QFileDialog, QFrame, QHBoxLayout,
    QLabel, QLineEdit, QListWidget, QListWidgetItem, QMenu, QMessageBox, QPlainTextEdit,
    QPushButton, QStackedWidget, QSystemTrayIcon, QVBoxLayout, QWidget, QInputDialog,
)

CORE = "/usr/lib/panel-vpn/panel-core"
ICON = "/usr/share/icons/hicolor/scalable/apps/panel-vpn.svg"
DATA = Path(QStandardPaths.writableLocation(QStandardPaths.GenericDataLocation)) / "panel-vpn"
STORE = DATA / "state.json"
ALIGN = Qt.AlignCenter
STYLE = """
QWidget { color: #f5f5f6; background:#101011; font-size:14px; }
QFrame#top { background:#0b0b0c; border-bottom:1px solid #1c1c1e; }
QLabel { background:transparent; }
QLabel#muted { color:#a3a3aa; font-size:13px; }
QLabel#title { font-size:24px; font-weight:650; }
QLabel#clock { font-size:48px; font-weight:650; }
QLabel#notice { color:#f5be8c; font-size:13px; padding:6px; }
QLabel#status { background:#202022; border-radius:15px; color:#c6c6c9; padding:0 16px; }
QPushButton, QComboBox, QLineEdit, QPlainTextEdit { background:#202022; border:none;
 border-radius:12px; padding:9px 14px; }
QPushButton { font-weight:550; }
QPushButton:hover, QComboBox:hover { background:#2b2b2e; }
QPushButton:pressed { background:#39393d; }
QPushButton#primary { color:#101011; background:#f6f6f7; }
QPushButton#primary:hover { background:#dfdfe2; }
QPushButton#nav { background:transparent; color:#a9a9ae; padding:9px 13px; }
QPushButton#nav:hover { color:white; }
QPushButton#nav:checked { background:#202022; color:white; }
QPushButton#exit { color:#ff8585; background:transparent; }
QPushButton:disabled, QComboBox:disabled, QCheckBox:disabled { color:#737378; }
QComboBox { padding-right:22px; }
QComboBox::down-arrow { image:none; width:0; height:0; }
QComboBox::drop-down { border:0; width:24px; }
QComboBox QAbstractItemView, QMenu { padding:5px; background:#1b1b1e; selection-background-color:#39393e; }
QListWidget { outline:0; border:none; background:#101011; }
QListWidget::item { background:#1a1a1c; border-radius:11px; margin-bottom:5px; padding:11px; }
QListWidget::item:hover { background:#222225; }
QListWidget::item:selected { background:#303034; }
QCheckBox { spacing:12px; padding:10px 0; }
QCheckBox::indicator, QListWidget::indicator {width:16px; height:16px; border-radius:5px;
 border:1px solid #606067; margin-right:6px;}
QCheckBox::indicator:checked, QListWidget::indicator:checked {background:#74dfbb; border:1px solid #74dfbb;}
QScrollBar:vertical { width:7px; background:#141416; }
QScrollBar::handle:vertical { border-radius:3px; background:#444449; min-height:20px; }
QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical { height:0; }
"""


def theme(app):
    app.setStyle("Fusion")
    for path in (Path(__file__).parent / "fonts").glob("Inter-*.ttf"):
        QFontDatabase.addApplicationFont(str(path))
    app.setFont(QFont("Inter", 10))
    app.setStyleSheet(STYLE)


def encode(value):
    return (json.dumps(value, ensure_ascii=False, separators=(",", ":")) + "\n").encode()


def save(path, value):
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        try:
            f.write(encode(value))
            f.flush()
            os.fsync(f.fileno())
            f.close()
            os.replace(f.name, path)
        finally:
            Path(f.name).unlink(missing_ok=True)


def call(command, value):
    result = subprocess.run([CORE, command], input=encode(value), capture_output=True, timeout=6)
    obj = json.loads(result.stdout)
    if "error" in obj:
        raise ValueError(obj["error"])
    return obj


def label(text, style="", center=False):
    item = QLabel(text)
    item.setTextFormat(Qt.PlainText)
    item.setObjectName(style)
    if center:
        item.setAlignment(ALIGN)
    return item


def button(text, fn, style=""):
    b = QPushButton(text)
    b.setObjectName(style)
    b.clicked.connect(lambda: fn())
    b.setCursor(Qt.PointingHandCursor)
    return b


def row(*items):
    layout = QHBoxLayout()
    layout.setSpacing(9)
    for it in items:
        if it is None:
            layout.addStretch()
        else:
            layout.addWidget(it)
    return layout


class Dropdown(QComboBox):
    def paintEvent(self, event):
        super().paintEvent(event)
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        p.setPen(QPen(QColor("#a3a3aa"), 1.5, Qt.SolidLine, Qt.RoundCap))
        x, y = self.width()-18, self.height()//2
        p.drawLine(x-4, y-2, x, y+2)
        p.drawLine(x, y+2, x+4, y-2)
        p.end()


def combo(items):
    w = Dropdown()
    w.addItems(items)
    w.setSizeAdjustPolicy(QComboBox.AdjustToMinimumContentsLengthWithIcon)
    w.setMinimumContentsLength(12)
    w.setMinimumWidth(max(w.fontMetrics().horizontalAdvance(item) for item in items) + 60 if items else 180)
    return w


class Metric(QWidget):
    def __init__(self, title, unit):
        super().__init__()
        self.title, self.unit = title, unit
        self.setMinimumSize(142, 102)
        self.reset()

    def reset(self):
        self.history = [0] * 40
        self.value = None
        self.update()

    def sample(self, v):
        self.value = v
        self.history = self.history[1:] + [v or 0]
        self.update()

    def paintEvent(self, _):
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        p.setPen(Qt.NoPen)
        p.setBrush(QColor("#1c1c1e"))
        p.drawRoundedRect(self.rect(), 16, 16)
        p.setPen(QColor("#b1b1b8"))
        p.drawText(16, 24, self.title)
        f = QFont(self.font())
        if self.value is not None:
            f.setPixelSize(21)
            f.setWeight(QFont.DemiBold)
            p.setFont(f)
            p.setPen(QColor("white"))
            val = str(self.value) if self.unit == "мс" else f"{self.value:.1f}".replace(".", ",")
            p.drawText(16, 55, val)
            x = p.fontMetrics().horizontalAdvance(val) + 22
            p.setFont(self.font())
            p.setPen(QColor("#aaaab0"))
            p.drawText(x, 55, self.unit)
        else:
            p.drawText(16, 55, "Нет данных")
        scale = max(max(self.history), 1e-6)
        for i, v in enumerate(self.history):
            x = 16 + round(i * (self.width()-32) / 39)
            h = 2 + round(21 * v / scale)
            p.setPen(QPen(QColor("#72dfb7" if v and i > 34 else "#626268"), 2, Qt.SolidLine, Qt.RoundCap))
            p.drawLine(x, 86, x, 86-h)
        p.end()


class Panel(QWidget):
    def __init__(self):
        super().__init__()
        self.setWindowTitle("Panel")
        self.setWindowIcon(QIcon(ICON))
        self.setMinimumSize(680, 520)
        self.resize(880, 605)
        self.core = self.worker = self.started = None
        self.exiting = self.stopping = False
        self.catalog = call("catalog", {})
        self.state = json.loads(STORE.read_bytes()) if STORE.exists() else {}
        self.data = self.state.setdefault("data", {"profiles": [], "sources": []})
        self.rules = self.state.setdefault("routes", self.catalog["presets"][-1][1].copy())
        self.favorites = self.state.setdefault("favorites", [])
        self.pages = QStackedWidget()
        self.tabs = []
        root = QVBoxLayout(self)
        root.setContentsMargins(0, 0, 0, 0)
        root.setSpacing(0)
        bar = QFrame()
        bar.setObjectName("top")
        top = QHBoxLayout(bar)
        top.setContentsMargins(16, 10, 16, 10)
        for i, name in enumerate(("Обзор", "Серверы", "Маршруты", "Настройки")):
            if i == 3:
                top.addStretch()
            b = button(name, lambda x=i: self.show_tab(x), "nav")
            b.setCheckable(True)
            top.addWidget(b)
            self.tabs.append(b)
        root.addWidget(bar)
        self.notice = label("", "notice", True)
        self.notice.setWordWrap(True)
        self.notice.hide()
        root.addWidget(self.notice)
        root.addWidget(self.pages, 1)
        self.tray = QSystemTrayIcon(self.windowIcon(), self)
        menu = QMenu(self)
        menu.addAction("Открыть Panel", self.restore)
        self.tray_toggle = menu.addAction("Подключить", self.toggle)
        menu.addSeparator()
        menu.addAction("Выйти из Panel", self.quit)
        self.tray.setContextMenu(menu)
        self.tray.activated.connect(lambda reason: self.restore() if reason == QSystemTrayIcon.Trigger else None)
        self.overview()
        self.servers_page()
        self.routes_page()
        self.settings_page()
        self.refresh()
        self.show_tab(0)
        self.ticker = QTimer(self)
        self.ticker.timeout.connect(self.tick)
        self.ticker.start(500)

    def page(self):
        page = QWidget()
        layout = QVBoxLayout(page)
        layout.setContentsMargins(23, 18, 23, 22)
        layout.setSpacing(12)
        self.pages.addWidget(page)
        return layout

    def show_tab(self, index):
        self.pages.setCurrentIndex(index)
        for i, tab in enumerate(self.tabs):
            tab.setChecked(i == index)

    def message(self, text=""):
        self.notice.setText(text)
        self.notice.setVisible(bool(text))

    def persist(self):
        try:
            save(STORE, self.state)
        except OSError:
            self.message("Не удалось сохранить данные. Проверьте права на папку Panel.")

    def overview(self):
        pane = self.page()
        self.status = label("Отключено", "status", True)
        self.status.setFixedHeight(31)
        self.clock = label("00:00:00", "clock", True)
        self.pick = combo([])
        self.pick.setFixedWidth(296)
        self.pick.activated.connect(self.select)
        self.connect = button("Подключить", self.toggle, "primary")
        self.connect.setFixedSize(222, 48)
        self.connect.setStyleSheet("border-radius:24px; font-size:16px;")
        self.mode = combo(["VPN (TUN)", "Локальный прокси"])
        self.mode.setCurrentIndex(int(self.state.get("local", False)))
        self.mode.currentIndexChanged.connect(self.mode_changed)
        self.hint = label("", "muted", True)
        pane.addStretch()
        pane.addWidget(self.status, 0, ALIGN)
        pane.addWidget(self.clock)
        pane.addWidget(self.pick, 0, ALIGN)
        pane.addWidget(self.connect, 0, ALIGN)
        pane.addLayout(row(None, self.mode, button("Маршруты", lambda: self.show_tab(2), "nav"), None))
        pane.addWidget(self.hint)
        pane.addStretch()
        self.metrics = [Metric("Загрузка", "Мбит/с"), Metric("Отдача", "Мбит/с"), Metric("Задержка", "мс")]
        cards = row(*self.metrics)
        for i in range(3):
            cards.setStretch(i, 1)
        pane.addLayout(cards)

    def mode_changed(self):
        self.state["local"] = bool(self.mode.currentIndex())
        self.persist()
        self.refresh()

    def servers_page(self):
        pane = self.page()
        self.add = button("Импорт", self.import_dialog, "primary")
        self.reload = button("Обновить", lambda: self.merge(None))
        self.delete = button("Удалить", self.remove)
        pane.addLayout(row(label("Серверы", "title"), None, self.delete, self.reload, self.add))
        self.filter = QLineEdit()
        self.filter.setPlaceholderText("Поиск по названию или протоколу")
        self.filter.textChanged.connect(self.populate)
        self.starred = button("Избранное", self.populate)
        self.starred.setCheckable(True)
        self.starred.setStyleSheet("QPushButton:checked {background:#eee; color:#111;}")
        pane.addLayout(row(self.starred, self.filter))
        self.list = QListWidget()
        self.list.itemClicked.connect(lambda item: self.select(item.data(Qt.UserRole)))
        self.list.itemActivated.connect(lambda item: self.select(item.data(Qt.UserRole)))
        self.list.itemChanged.connect(self.favorite)
        pane.addWidget(self.list)
        pane.addWidget(label("Галочка добавляет сервер в избранное. Нажмите на название, чтобы выбрать его.", "muted"))

    def populate(self):
        needle = self.filter.text().casefold().strip()
        self.list.blockSignals(True)
        self.list.clear()
        for i, p in enumerate(self.data["profiles"]):
            if self.starred.isChecked() and i not in self.favorites:
                continue
            desc = self.description(i)
            if needle not in desc.casefold():
                continue
            item = QListWidgetItem(desc)
            item.setData(Qt.UserRole, i)
            item.setCheckState(Qt.Checked if i in self.favorites else Qt.Unchecked)
            self.list.addItem(item)
            if i == self.state.get("selected", 0):
                self.list.setCurrentItem(item)
        self.list.blockSignals(False)

    def description(self, index):
        profile = self.data["profiles"][index]
        owners = ", ".join(f"Подписка {n}" if n else "Вручную" for n in profile["owners"])
        return f'{profile["label"]}    ·    {profile["out"]["type"].upper()}    ·    {owners}'

    def favorite(self, item):
        i = item.data(Qt.UserRole)
        if item.checkState() == Qt.Checked:
            if i not in self.favorites:
                self.favorites.append(i)
        elif i in self.favorites:
            self.favorites.remove(i)
        self.persist()
        if self.starred.isChecked():
            QTimer.singleShot(0, self.populate)

    def select(self, index):
        if self.core or self.worker:
            return
        self.state["selected"] = index
        self.pick.setCurrentIndex(index)
        self.persist()

    def remove(self):
        i = self.pick.currentIndex()
        if i < 0:
            return
        if QMessageBox.question(self, "Удалить сервер?", "Сервер из подписки может вернуться при обновлении.") != QMessageBox.Yes:
            return
        self.data["profiles"].pop(i)
        self.favorites[:] = [n - (n > i) for n in self.favorites if n != i]
        self.state["selected"] = max(0, min(i, len(self.data["profiles"])-1))
        self.persist()
        self.refresh()

    def import_dialog(self):
        dialog = QDialog(self)
        dialog.setWindowTitle("Импорт серверов")
        dialog.resize(510, 270)
        v = QVBoxLayout(dialog)
        text = QPlainTextEdit()
        text.setPlaceholderText("Вставьте подписки HTTPS или ссылки на серверы, каждую с новой строки")
        v.addWidget(text)
        v.addLayout(row(None, button("Отмена", dialog.reject), button("Добавить", dialog.accept, "primary")))
        if dialog.exec() == QDialog.Accepted and text.toPlainText().strip():
            self.merge(text.toPlainText())

    def merge(self, text):
        if self.worker or self.core:
            return
        self.message("Обновляем список серверов…")
        self.worker = p = QProcess(self)
        self.refresh()
        def finish():
            if self.worker is not p:
                return
            try:
                result = json.loads(bytes(p.readAllStandardOutput()))
                if "error" in result:
                    self.message(result["error"])
                else:
                    remap = result.pop("remap")
                    index = self.state.get("selected", 0)
                    self.state["selected"] = (remap[index] or 0) if index < len(remap) else 0
                    self.favorites[:] = [remap[i] for i in self.favorites if i < len(remap) and remap[i] is not None]
                    self.data = self.state["data"] = result
                    self.message(f'Пропущено {result["skipped"]}  ·  Ошибок подписки {result["failed"]}' if result["skipped"] or result["failed"] else "")
                    self.persist()
            except (ValueError, KeyError):
                self.message("Не удалось обновить профили")
            self.worker = None
            self.refresh()
            p.deleteLater()
        p.finished.connect(finish)
        p.errorOccurred.connect(lambda err: finish() if err == QProcess.FailedToStart else None)
        p.start(CORE, ["merge"])
        p.write(encode({"input": text, "data": self.data}))
        p.closeWriteChannel()

    def routes_page(self):
        pane = self.page()
        pane.addLayout(row(label("Маршруты", "title"), None, button("Импорт", self.load_rules), button("Экспорт", self.export_rules)))
        self.kind = combo(["Выбранные напрямую", "Только выбранные через VPN"])
        self.kind.setCurrentIndex(int(self.rules["only"]))
        self.kind.activated.connect(self.changed_rules)
        self.preset = combo(["Шаблоны"] + [p[0] for p in self.catalog["presets"]])
        self.preset.activated.connect(self.use_preset)
        pane.addLayout(row(self.kind, self.preset, button("Добавить", self.new_rule)))
        self.route_info = label("", "muted")
        pane.addWidget(self.route_info)
        self.group = combo(["Все"] + self.catalog["groups"])
        self.group.currentIndexChanged.connect(self.render_rules)
        self.query = QLineEdit()
        self.query.setPlaceholderText("Найти приложение или домен")
        self.query.textChanged.connect(self.render_rules)
        pane.addLayout(row(self.group, self.query))
        self.apps = QListWidget()
        self.apps.itemChanged.connect(self.changed_rules)
        pane.addWidget(self.apps)
        pane.addWidget(label("Правила действуют в режиме TUN со следующего подключения.", "muted"))
        self.render_rules()

    def use_preset(self, index):
        if index:
            self.rules.update({"only": self.catalog["presets"][index-1][1]["only"], "selected": self.catalog["presets"][index-1][1]["selected"][:]})
            self.kind.setCurrentIndex(int(self.rules["only"]))
            self.preset.setCurrentIndex(0)
            self.persist()
            self.render_rules()

    def render_rules(self):
        self.apps.blockSignals(True)
        self.apps.clear()
        query = self.query.text().casefold()
        group = self.group.currentIndex() - 1
        for key, g, title in self.catalog["apps"] + [[s, 4, s] for s in self.rules["custom"]]:
            checked = key in self.rules["selected"]
            if group not in (-1, g) and not (group == 5 and checked):
                continue
            if query not in (title + key).casefold():
                continue
            item = QListWidgetItem(title + "     ·     " + self.catalog["groups"][g])
            item.setData(Qt.UserRole, key)
            item.setCheckState(Qt.Checked if checked else Qt.Unchecked)
            self.apps.addItem(item)
        self.apps.blockSignals(False)
        self.update_summary()

    def changed_rules(self, item):
        selected = set(self.rules["selected"])
        if isinstance(item, QListWidgetItem):
            key = item.data(Qt.UserRole)
            (selected.add if item.checkState() == Qt.Checked else selected.discard)(key)
        self.rules.update(only=bool(selected and self.kind.currentIndex()), selected=sorted(selected))
        self.persist()
        self.update_summary()
        if self.group.currentIndex() == 6:
            QTimer.singleShot(0, self.render_rules)

    def update_summary(self):
        n = len(self.rules["selected"])
        if n and self.rules["only"]:
            self.route_info.setText(f"Через VPN {n}   ·   Остальной трафик напрямую")
        else:
            self.route_info.setText(f"Напрямую {n}   ·   Остальной трафик через VPN" if n else "Весь трафик через VPN")

    def new_rule(self):
        text, ok = QInputDialog.getText(self, "Новое правило", "Домен, путь к программе или PID")
        if ok and text.strip():
            try:
                if text.strip().isdecimal() and text.strip().isascii():
                    text = os.readlink(f"/proc/{int(text)}/exe")
                updated = call("rules", {"routes": self.rules, "add": text})
                updated["only"] = bool(self.kind.currentIndex())
                self.rules.update(updated)
                self.group.setCurrentIndex(5)
                self.query.clear()
                self.persist()
                self.render_rules()
            except (ValueError, OSError):
                self.message("Проверьте домен, путь к файлу или PID")

    def load_rules(self):
        path, _ = QFileDialog.getOpenFileName(self, "Импорт правил", "", "Panel (*.panel)")
        if not path:
            return
        try:
            with open(path, "rb") as f:
                raw = f.read(262145)
            if len(raw) > 262144:
                raise ValueError()
            file = json.loads(raw)
            if set(file) != {"format", "version", "routes"} or file["version"] != 1 or file["format"] != "panel-rules":
                raise ValueError()
            incoming = file["routes"]
            if incoming["zapret"]["enabled"]:
                if QMessageBox.question(self, "Запрет", "WinDivert работает только в Windows. Загрузить маршруты без правил «Запрета»?", QMessageBox.Yes | QMessageBox.No, QMessageBox.No) != QMessageBox.Yes:
                    return
                incoming["zapret"]["enabled"] = False
            incoming = call("rules", {"routes": incoming})
            mode = "Только выбранные через VPN" if incoming["only"] else "Выбранные напрямую"
            if QMessageBox.question(self, "Заменить маршруты?", f'{mode}  ·  Выбрано {len(incoming["selected"])}') == QMessageBox.Yes:
                self.rules.update(incoming)
                self.kind.setCurrentIndex(int(self.rules["only"]))
                self.persist()
                self.message()
                self.render_rules()
        except (ValueError, KeyError, TypeError, OSError, RecursionError):
            self.message("Не удалось прочитать правила. Проверьте формат и пути к программам Linux.")

    def export_rules(self):
        if any(s.startswith("/") for s in self.rules["custom"]):
            if QMessageBox.question(self, "Экспорт", "В файл войдут локальные пути, в том числе возможное имя пользователя. Продолжить?") != QMessageBox.Yes:
                return
        path, _ = QFileDialog.getSaveFileName(self, "Экспорт правил", "Panel-rules.panel", "Panel (*.panel)")
        if path:
            try:
                clean = call("rules", {"routes": self.rules})
                save(Path(path), {"format": "panel-rules", "version": 1, "routes": clean})
                self.message()
            except (ValueError, OSError):
                self.message("Не удалось сохранить файл правил")

    def settings_page(self):
        pane = self.page()
        pane.addWidget(label("Настройки", "title"))
        self.tray_pref = QCheckBox("Оставлять Panel в трее после закрытия")
        self.tray_pref.setChecked(bool(self.state.get("tray", False)))
        self.tray_pref.toggled.connect(self.settings_changed)
        pane.addWidget(self.tray_pref)
        pane.addWidget(label("Если в панели рабочего стола нет трея, закрытие завершит соединение.", "muted"))
        self.engine = QCheckBox("Использовать Xray для совместимых серверов")
        self.engine.setEnabled(Path("/usr/bin/xray").is_file())
        self.engine.setChecked(bool(self.state.get("xray")) and self.engine.isEnabled())
        self.engine.toggled.connect(self.settings_changed)
        pane.addWidget(self.engine)
        pane.addWidget(label("Для Xray нужен /usr/bin/xray. За маршруты и TUN отвечает sing-box.", "muted"))
        pane.addSpacing(12)
        pane.addWidget(label("Panel   ·   Arch Linux   ·   Предварительная версия 1.7.2"))
        info = label("В Hyprland для TUN запустите агент polkit. Для локального прокси укажите в приложении HTTP или SOCKS5 на 127.0.0.1, порт 10808. «Запрет» для Windows здесь не запускается.", "muted")
        info.setWordWrap(True)
        pane.addWidget(info)
        location = label(f"Профили и ключи хранятся без шифрования в закрытом файле вашего пользователя. Не передавайте его другим людям.\n{STORE}", "muted")
        location.setWordWrap(True)
        pane.addWidget(location)
        pane.addStretch()
        pane.addWidget(button("Выйти из Panel", self.quit, "exit"), 0, ALIGN)
        self.tray.setVisible(self.tray_pref.isChecked())

    def settings_changed(self):
        self.state.update(tray=self.tray_pref.isChecked(), xray=self.engine.isChecked())
        self.tray.setVisible(self.tray_pref.isChecked())
        self.persist()

    def refresh(self):
        profiles = self.data["profiles"]
        free = not self.core and not self.worker
        self.pick.clear()
        if profiles:
            self.pick.addItems([p['label'] + '   ·   ' + ', '.join(f'Подписка {n}' if n else 'Вручную' for n in p['owners']) for p in profiles])
            self.pick.setCurrentIndex(self.state.get("selected", 0))
        else:
            self.pick.addItem("Серверы ещё не добавлены")
        self.pick.setEnabled(free and bool(profiles))
        self.add.setEnabled(free)
        self.delete.setEnabled(free and bool(profiles))
        self.reload.setEnabled(free and bool(self.data.get("sources")))
        self.list.setEnabled(free)
        self.mode.setEnabled(free)
        self.engine.setEnabled(free and Path("/usr/bin/xray").is_file())
        self.populate()
        self.connect.setEnabled(not self.worker and not self.stopping)
        if self.stopping:
            action, status = "Отключение…", "Отключение…"
        elif self.started:
            action, status = "Отключить", "Подключено" if not self.mode.currentIndex() else "Прокси запущен"
        elif self.core:
            action, status = "Отменить", "Подключение…"
        else:
            action, status = ("Подключить" if profiles else "Добавить сервер"), "Отключено"
        self.connect.setText(action)
        self.tray_toggle.setText(action)
        self.tray_toggle.setEnabled(self.connect.isEnabled())
        self.status.setText(status)
        self.tray.setToolTip("Panel  ·  " + status)
        self.status.setStyleSheet("color:#6be0b8; background:#142c24;" if self.started else "")
        self.hint.setText("HTTP  /  SOCKS5     127.0.0.1:10808" if self.mode.currentIndex() else "Системный туннель  ·  TUN")
        self.tick()

    def tick(self):
        seconds = int(time.monotonic() - self.started) if self.started else 0
        self.clock.setText(f"{seconds//3600:02}:{seconds//60%60:02}:{seconds%60:02}")

    def toggle(self):
        if self.stopping or self.worker:
            return
        if self.core:
            self.stopping = True
            self.core.closeWriteChannel()
            self.refresh()
            return
        self.restore()
        if not self.data["profiles"]:
            self.import_dialog()
            return
        self.message()
        local = self.mode.currentIndex() == 1
        self.core = p = QProcess(self)
        self.failure = ""
        p.readyReadStandardOutput.connect(lambda: self.network_events(p))
        p.finished.connect(lambda code, _: self.finished(p, code))
        p.errorOccurred.connect(lambda err: self.finished(p, 127) if err == QProcess.FailedToStart else None)
        req = {"out": self.data["profiles"][self.pick.currentIndex()]["out"],
               "routes": self.rules, "xray": self.engine.isChecked()}
        self.refresh()
        if local:
            p.start(CORE, ["local"])
        else:
            p.start("/usr/bin/pkexec", ["--disable-internal-agent", CORE, "tun"])
        p.write(encode(req))

    def network_events(self, p):
        while self.core is p and p.canReadLine():
            try:
                ev = json.loads(bytes(p.readLine()))
            except ValueError:
                continue
            if ev.get("ready") and not self.stopping:
                self.started = time.monotonic()
                self.refresh()
            elif "down" in ev:
                self.metrics[0].sample(ev["down"] / 125000)
                self.metrics[1].sample(ev["up"] / 125000)
            elif "delay" in ev:
                self.metrics[2].sample(ev["delay"])
                if ev["delay"] is None:
                    self.hint.setText("Ядро запущено  ·  Сервер не ответил на проверку")
                else:
                    self.refresh()
            elif ev.get("error"):
                self.failure = ev["error"]

    def finished(self, p, code):
        if self.core is not p:
            return
        self.network_events(p)
        if not self.stopping:
            self.message(self.failure or ("Проверьте агент polkit и подтвердите запрос на запуск TUN" if code in (126, 127) else "Соединение прервано"))
        self.core = self.started = None
        self.stopping = False
        for metric in self.metrics:
            metric.reset()
        p.deleteLater()
        self.refresh()
        if self.exiting:
            QApplication.quit()

    def restore(self):
        self.showNormal()
        self.raise_()
        self.activateWindow()

    def shutdown(self):
        if self.worker:
            self.worker.kill()
        if self.core:
            self.stopping = True
            self.core.closeWriteChannel()
            self.core.waitForFinished(5200)

    def quit(self):
        self.exiting = True
        self.tray.hide()
        if self.core:
            if not self.stopping:
                self.toggle()
        else:
            QApplication.quit()

    def closeEvent(self, event):
        event.ignore()
        if self.tray.isVisible() and QSystemTrayIcon.isSystemTrayAvailable() and not self.exiting:
            self.hide()
        else:
            self.quit()


def main():
    os.umask(0o077)
    app = QApplication(sys.argv)
    app.setApplicationName("Panel")
    app.setDesktopFileName("panel-vpn")
    theme(app)
    app.setQuitOnLastWindowClosed(False)
    if os.geteuid() == 0:
        QMessageBox.warning(None, "Panel", "Запустите Panel от обычного пользователя.")
        return 1
    try:
        DATA.mkdir(mode=0o700, parents=True, exist_ok=True)
        guard = QLockFile(str(DATA / "panel.lock"))
        if not guard.tryLock(0):
            QMessageBox.information(None, "Panel", "Panel уже работает. Проверьте системный трей.")
            return 0
        panel = Panel()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError):
        QMessageBox.critical(None, "Panel", "Не удалось запустить Panel. Проверьте пакет и папку данных.")
        return 1
    app.aboutToQuit.connect(panel.shutdown)
    panel.show()
    return app.exec()


if __name__ == "__main__":
    sys.exit(main())
