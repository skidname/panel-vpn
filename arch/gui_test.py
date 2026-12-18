"""Wayland smoke test of the installed desktop with synthetic profiles only."""
import importlib.util
import json
import os
from pathlib import Path
import tempfile
import time
import sys
import subprocess

with tempfile.TemporaryDirectory() as temp:
    os.environ["XDG_DATA_HOME"] = temp
    source = "/usr/lib/panel-vpn/panel.py"
    spec = importlib.util.spec_from_file_location("panel", source)
    panel = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(panel)
    from PySide6.QtTest import QTest
    app = panel.QApplication([])
    app.setStyle("Fusion")
    app.setStyleSheet(panel.STYLE)
    assert app.platformName() == "wayland", app.platformName()
    widget = panel.Panel()
    widget.show()
    QTest.qWait(150)
    assert widget.isVisible()
    assert not widget.data["profiles"]
    widget.tabs[1].click()
    widget.merge("socks5://127.0.0.1:23456#Berlin\nsocks5://127.0.0.1:23457#Warsaw")
    def wait_for(done):
        end = time.monotonic() + 10
        while not done() and time.monotonic() < end:
            QTest.qWait(40)
        assert done(), widget.notice.text()
    wait_for(lambda: not widget.worker)
    assert widget.list.count() == 2, widget.notice.text()
    widget.select(1)
    widget.list.item(1).setCheckState(panel.Qt.Checked)
    assert widget.favorites == [1]
    widget.tabs[2].click()
    widget.use_preset(2)
    assert widget.rules["only"] and "openai" in widget.rules["selected"]
    assert panel.call("rules", {"routes":widget.rules}) == widget.rules
    widget.mode.setCurrentIndex(1)
    widget.tabs[0].click()
    widget.connect.click()
    wait_for(lambda: bool(widget.started))
    widget.connect.click()
    wait_for(lambda: not widget.core)
    assert widget.started is None
    assert panel.STORE.stat().st_mode & 0o777 == 0o600
    for i in range(4):
        widget.tabs[i].click()
        QTest.qWait(100)
        assert widget.pages.currentIndex() == i
        assert widget.grab().save(f"/home/builder/page-{i}.png")
    widget.shutdown()
    print("Qt Wayland import, routing, proxy start/stop, persistence and tabs OK")
