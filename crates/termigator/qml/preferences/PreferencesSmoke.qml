import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs as Dialogs
import QtQuick.Window
import org.kde.kirigami as Kirigami
import Termigator.Terminal.Probe

// Offscreen check of the settings dialog (tests/preferences_smoke.rs): opens it through the
// Settings action, edits with real key presses, Apply / Restore Defaults / Cancel / OK, then saves
// a grab of the last page and quits with 0 (1 after a console.error).
Item {
    id: check

    required property var shell
    property int step: 0
    property int waited: 0
    property int applied: 0
    property int changed: 0
    property var dlg: null
    // The window's size at opening: switching pages must not change it.
    property real openWidth: 0
    property real openHeight: 0
    // What each page needed while hidden: showing it must not change that.
    property var openNeeds: []
    // The fields' x (window coordinates) per page, for the one-field-line check.
    property var fieldXs: []

    Component.onCompleted: {
        shell.openPreferences();
        dlg = shell.preferencesDialog;
    }

    function fail(reason) {
        console.error("termigator prefs smoke: FAILED at step " + step + ": " + reason);
        Qt.exit(1);
    }

    function expect(ok, what) {
        if (!ok)
            fail(what);
    }

    // The editor with objectName `name` somewhere below `item`.
    function find(name, item) {
        item = item || dlg.contentItem;
        if (item.objectName === name)
            return item;
        for (const child of item.children) {
            const hit = find(name, child);
            if (hit)
                return hit;
        }
        return null;
    }

    function button(text, item) {
        if ("clicked" in item && "text" in item && item.text.replace("&", "") === text)
            return item;
        for (const child of item.children) {
            const hit = button(text, child);
            if (hit)
                return hit;
        }
        return null;
    }

    // WCAG contrast ratio of two colours.
    function contrast(a, b) {
        const lum = c => {
            const f = v => v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
            return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b);
        };
        const la = lum(a), lb = lum(b);
        return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
    }

    function colorPicker(item) {
        const picker = Array.from(item.data).find(o => o instanceof Dialogs.ColorDialog);
        picker.options |= Dialogs.ColorDialog.DontUseNativeDialog;
        return picker;
    }

    function stored() {
        return JSON.parse(dlg.controller.load());
    }

    function press(key) {
        Probe.key(dlg, key, Qt.NoModifier, "");
    }

    // Model entries far longer than the page: a host with hundreds of fonts, or the CI container
    // with one, must lay out the same (a combo's implicit width follows its longest entry).
    readonly property string longName: "Extremely Long Monospace Family Name Nerd Font Propo Condensed Semibold Italic Oblique"

    // Every visible item below `item` that sticks out of `page` (coordinates mapped into the page).
    function overflows(item, page, out) {
        for (const child of item.children) {
            if (!child.visible || child.width <= 0 || child.height <= 0)
                continue;
            const p = child.mapToItem(page, 0, 0);
            if (p.x < -1 || p.x + child.width > page.width + 1)
                out.push(child + " (" + child.objectName + ") x=" + Math.round(p.x) + " w=" + Math.round(child.width) + " implicit=" + Math.round(child.implicitWidth) + " page=" + Math.round(page.width));
            overflows(child, page, out);
        }
        return out;
    }

    // The first Kirigami.FormLayout below `item` (a page's form).
    function findForm(item) {
        if (item instanceof Kirigami.FormLayout)
            return item;
        for (const child of item.children) {
            const hit = findForm(child);
            if (hit)
                return hit;
        }
        return null;
    }

    function isField(item) {
        return item instanceof QQC2.CheckBox || item instanceof QQC2.ComboBox
            || item instanceof QQC2.SpinBox || item instanceof QQC2.TextField;
    }

    // The form's visible fields, and the rows that start with one ("Unlimited" beside
    // Scrollback is not in the column).
    function fieldsOf(form) {
        return Array.from(form.children).filter(c => c.visible && (isField(c) || Array.from(c.children).some(f => f.visible && isField(f))));
    }

    function fullyVisible(item, viewport) {
        const y = item.mapToItem(viewport, 0, 0).y;
        return y >= -1 && y + item.height <= viewport.height + 1;
    }

    function reveal(item, page) {
        const view = page.viewport;
        const y = item.mapToItem(view.contentItem, 0, 0).y;
        view.contentY = Math.max(view.originY, Math.min(y, view.originY + view.contentHeight - view.height));
    }

    // Check the minimum width and scroll each overflowing form all the way down.
    function geometrySteps() {
        const list = [];
        for (let i = 0; i < 7; ++i) {
            list.push(() => {
                dlg.width = dlg.minimumWidth;
                dlg.pageList.currentIndex = i;
            });
            list.push(() => {
                const page = dlg.pageStack.children[i];
                const out = overflows(page, page, []);
                expect(dlg.width === dlg.minimumWidth && page.visible, "page " + i + " not shown at the minimum width");
                expect(out.length === 0, "page " + i + " overflows: " + out.join("; "));
                if (!(page instanceof PrefPage))
                    return;
                const view = page.viewport;
                const bar = page.QQC2.ScrollBar.vertical;
                expect(view.contentWidth <= view.width + 1 && !page.QQC2.ScrollBar.horizontal.visible, "page " + i + " scrolls horizontally");
                if (page.neededHeight <= view.height)
                    return;
                expect(bar.visible && bar.size < 1, "no vertical scroll bar on page " + i);
                const right = page.form.mapToItem(page, page.form.width, 0).x;
                expect(right <= bar.x + 1, "bar covers the form on page " + i);
                view.contentY = view.originY;
                bar.position = 1 - bar.size;
            });
            list.push(() => {
                const page = dlg.pageStack.itemAt(i);
                if (!(page instanceof PrefPage) || page.neededHeight <= page.viewport.height)
                    return;
                const view = page.viewport;
                const last = fieldsOf(page.form).pop();
                expect(view.atYEnd, "page " + i + " did not scroll to the end");
                expect(last && fullyVisible(last, view), "last field not visible on page " + i);
                view.contentY = view.originY;
            });
        }
        return list;
    }

    // Visit every page at the opening size to catch any delayed growth.
    function constantSizeSteps() {
        const list = [];
        for (let i = 0; i < 7; ++i) {
            list.push(() => {
                dlg.pageList.currentIndex = i;
            });
            list.push(() => {
                expect(dlg.pageStack.currentIndex === i, "page " + i + " not shown");
                const need = dlg.pageStack.itemAt(i).neededHeight;
                expect(need === openNeeds[i], "page " + i + " needs " + need + " shown, " + openNeeds[i] + " hidden");
                expect(dlg.width === openWidth && dlg.height === openHeight,
                    "window changed size on page " + i + ": opened " + openWidth + "x" + openHeight
                    + ", is " + dlg.width + "x" + dlg.height);
            });
        }
        list.push(() => {
            dlg.pageList.currentIndex = 0;
        });
        return list;
    }

    // Two steps per page: show it, remember the x (in window coordinates) of every field in
    // its field column; then all pages' fields must start on one line (±1 px).
    function fieldLineSteps() {
        const list = [];
        for (let i = 0; i < 7; ++i) {
            list.push(() => {
                dlg.pageList.currentIndex = i;
            });
            list.push(() => {
                const fields = fieldsOf(findForm(dlg.pageStack.children[i]));
                expect(fields.length > 0, "page " + i + " shows no fields");
                fieldXs[i] = fields.map(f => ({
                            "key": f.objectName || String(f),
                            "x": f.mapToItem(dlg.contentItem, 0, 0).x
                        }));
            });
        }
        list.push(() => {
            dlg.pageList.currentIndex = 0;
            const base = fieldXs[0][0];
            for (let p = 0; p < fieldXs.length; ++p)
                for (const f of fieldXs[p])
                    expect(Math.abs(f.x - base.x) <= 1, "field \"" + f.key + "\" on page " + p
                        + " starts at x " + f.x + ", the fields on page 0 at x " + base.x
                        + " (\"" + base.key + "\")");
        });
        return list;
    }

    readonly property var steps: [
        // Settings → Configure Termigator… opens it; nothing is changed yet.
        () => {
            dlg.fonts = [longName, "Mono"];
            const act = shell.shellActions.actions["settings.configure"];
            expect(act.enabled, "action not handled");
            act.trigger();
        },
        () => {
            expect(dlg.visible, "dialog not shown");
            openWidth = dlg.width;
            openHeight = dlg.height;
            for (let i = 0; i < dlg.pageStack.count; ++i)
                openNeeds.push(dlg.pageStack.itemAt(i).neededHeight);
            // The page it opens on fits the window (no text under the buttons, no scrolling).
            const first = dlg.pageStack.children[0];
            const want = Math.max(dlg.minimumHeight, Math.min(dlg.screenRoom, Math.ceil(first.neededHeight + dlg.height - first.viewport.height)));
            expect(dlg.pageStack.currentIndex === 0 && Math.abs(openHeight - want) <= 1,
                "Appearance needs window height " + want + ", opened at " + openHeight);
            console.info("termigator prefs smoke: opened " + dlg.runningStyle + " " + openWidth + "x" + openHeight);
            const titles = [];
            for (let i = 0; i < dlg.pageList.count; ++i) {
                dlg.pageList.currentIndex = i;
                titles.push(dlg.pageList.model[i].title);
            }
            expect(titles.join(",") === "Appearance,Terminal,Clipboard,Logging,Connections,Labels,Application", "pages " + titles);
            expect(dlg.pageStack.count === 7, "page count");
            const envPage = dlg.pageStack.itemAt(5);
            expect(envPage.environments.length === 4 && envPage.environments[0].name === "Production" && envPage.environments[0].color === "#da4453", "environment categories " + JSON.stringify(envPage.environments));
            dlg.pageList.currentIndex = 0;
            expect(!dlg.applyButton.enabled && !dlg.dirty, "Apply enabled before an edit");
            const placement = find("resource_footer_place");
            expect(placement.enabled && placement.currentValue === "one" && placement.valueAt(1) === "panes", "resource footer placement choices");
            dlg.edit("resource_footer", false);
            expect(!placement.enabled, "placement enabled with the resource footer off");
            dlg.edit("resource_footer", true);
            dlg.dirty = false;
            expect(find("font_size").value === 0, "font size " + find("font_size").value);
            expect(find("font_size").textFromValue(0, Qt.locale()) === (Qt.platform.os === "windows" ? "Default (11 pt)" : "Konsole's default"), "special text");
            expect(find("embedded_pyte_history").value === 10000, "history " + find("embedded_pyte_history").value);
            expect(find("color_scheme").model.indexOf("Solarized") > 0, "built-in schemes: " + find("color_scheme").model);
            expect(find("font_family").editText === "" && find("color_scheme").editText === "", "free-text combos not empty");
            expect(find("vnc_client").editable && find("vnc_client").editText === "", "VNC viewer: an editable list, automatic");
            expect(find("default_terminal").currentIndex === 0 && find("default_terminal").currentText === "Embedded in Termigator", "open sessions");
            expect(find("quick_style").count > 0 && ["org.kde.desktop", "org.kde.breeze", "Termigator.Style"].includes(find("quick_style").currentValue), "style combo " + find("quick_style").currentValue);
            expect(!find("style_restart_hint").visible, "restart hint before a style change");
            expect(find("bracketed_paste").checked && find("copy_on_select").checked === (Qt.platform.os === "windows") && find("paste_on_middle_click").checked, "check boxes");
        },
        ...constantSizeSteps(),
        ...fieldLineSteps(),
        // Settings → Labels: the color circle and the hex text sit inside their button, with a
        // margin on every side (org.kde.desktop gives a custom contentItem no padding).
        () => {
            dlg.width = dlg.minimumWidth;
            dlg.pageList.currentIndex = 5;
        },
        () => {
            const env = dlg.pageStack.itemAt(5);
            expect(env.rowList.count > 0, "no label rows");
            const margin = Kirigami.Units.smallSpacing;
            for (let r = 0; r < env.rowList.count; ++r) {
                const row = env.rowList.itemAtIndex(r);
                const btn = row.children[1];
                const ask = row.children[2];
                expect(btn && btn.contentItem, "no color button in row " + r);
                expect(ask.checked === (r === 0) && ask.Accessible.name.includes(env.rowModel.get(r).name), "label confirmation in row " + r);
                expect(ask.width >= ask.implicitWidth - 1 && row.children[3].x + row.children[3].width <= env.rowList.width + 1,
                    "label controls do not fit row " + r + " at the minimum width");
                for (const part of btn.contentItem.children) {
                    const p = part.mapToItem(btn, 0, 0);
                    expect(p.x >= margin - 0.5 && p.y >= margin - 0.5
                        && p.x + part.width <= btn.width - margin + 0.5
                        && p.y + part.height <= btn.height - margin + 0.5,
                        "color button part outside: row " + r + " x=" + Math.round(p.x)
                        + " y=" + Math.round(p.y) + " w=" + Math.round(part.width)
                        + " h=" + Math.round(part.height) + " btn=" + Math.round(btn.width) + "x" + Math.round(btn.height));
                }
            }
            const row = env.rowList.itemAtIndex(0);
            const picker = colorPicker(env);
            row.children[1].click();
            expect(picker.visible && String(picker.selectedColor) === "#da4453", "label picker did not start at the stored color");
            picker.selectedColor = "#123456";
            picker.accepted();
            picker.close();
            expect(env.environments[0].color === "#123456" && stored().environments[0].color === "#da4453", "new color must be confined to the draft");
            const removed = env.environments[0].id;
            env.rowList.itemAtIndex(0).children[3].click();
            expect(env.environments.length === 3 && !env.environments.some(e => e.id === removed), "Remove left the label in the draft");
            expect(stored().environments.some(e => e.id === removed), "Remove modified the saved labels before Apply");
            dlg.reload();
            expect(env.environments.length === 4 && env.environments[0].color === "#da4453", "reload did not discard the label edits");
            dlg.pageList.currentIndex = 0;
        },
        // Connections, shown: a hidden page is disabled (TabPages), so a field there reads
        // disabled even while its own binding would enable it. Both belong to this page.
        () => {
            dlg.pageList.currentIndex = 4;
        },
        () => {
            // The "default"/hint text of a field stays readable (the style's own colour was too faint on light).
            const hint = find("rdp_client");
            expect(hint && contrast(hint.placeholderTextColor, Qt.color(dlg.color)) >= 4, "placeholder contrast " + (hint ? contrast(hint.placeholderTextColor, Qt.color(dlg.color)) : "no field"));
            expect(find("ssh_keepalive").checked && find("ssh_keepalive_seconds").enabled, "keepalive seconds");
            dlg.pageList.currentIndex = 0;
        },
        // The themes belong to the Termigator style; one that is only dark has no light or dark to
        // choose. Restore Defaults keeps the interface style.
        () => {
            const own = find("quick_style").currentValue === "Termigator.Style"; // run with TERMIGATOR_SMOKE_STYLE
            expect(find("theme").visible === own, "a theme without the Termigator style");
            dlg.edit("quick_style", "Termigator.Style");
            expect(find("theme").visible && find("theme").count === 12 && find("style_restart_hint").visible === !own, "themes " + find("theme").count);
            expect(find("theme").currentValue === "termigator" && find("ui_theme").enabled, "default theme " + find("theme").currentValue);
            dlg.edit("theme", "gruvbox");
            expect(!find("ui_theme").enabled, "light offered for a dark theme");
            // A theme with an accent of its own offers the desktop's as a third entry.
            const accent = find("accent_color");
            dlg.edit("theme", "termigator");
            expect(accent.count === 3 && accent.currentIndex === 0, "own accent: " + accent.count + " " + accent.currentIndex);
            accent.activated(1);
            expect(dlg.draft.accent_color === "desktop" && accent.currentIndex === 1 && accent.currentText === "Follow the desktop", "desktop: " + accent.currentText);
            dlg.edit("theme", "black");
            expect(accent.count === 2 && accent.currentIndex === 0, "desktop without own: " + accent.count + " " + accent.currentIndex);
            const picker = colorPicker(accent.parent);
            accent.activated(accent.count - 1);
            expect(picker.visible, "Custom did not open the accent picker");
            picker.selectedColor = "#112233";
            picker.accepted();
            picker.close();
            expect(dlg.draft.accent_color === "#112233" && accent.currentIndex === 1, "custom without own: " + accent.currentIndex);
            const swatch = Array.from(accent.parent.children).find(item => item instanceof QQC2.Button);
            swatch.click();
            expect(picker.visible && String(picker.selectedColor) === "#112233", "swatch did not reopen the picker with the chosen accent");
            picker.close();
            dlg.edit("theme", "termigator");
            expect(accent.count === 3 && accent.currentIndex === 2, "custom with own: " + accent.currentIndex);
            dlg.restoreDefaults();
            expect(dlg.draft.quick_style === "Termigator.Style" && dlg.draft.theme === "termigator", "restored " + dlg.draft.quick_style + " " + dlg.draft.theme);
            dlg.reload();
        },
        // Long model entries must not widen the form beyond the page, at the minimum window width.
        () => {
            dlg.schemes = dlg.schemes.concat([longName]);
            dlg.styles = dlg.styles.concat([longName]);
        },
        ...geometrySteps(),
        ...fieldLineSteps(),
        () => {
            dlg.height = dlg.minimumHeight;
            dlg.pageList.currentIndex = 6;
            dlg.requestActivate();
        },
        () => {
            const page = dlg.pageStack.itemAt(6);
            const p = page.mapToItem(dlg.contentItem, page.width / 2, 20);
            expect(dlg.height === dlg.minimumHeight, "switching pages overrode the resized height");
            Probe.wheel(dlg, p.x, p.y, 0, -120, Qt.NoModifier);
        },
        () => {
            const page = dlg.pageStack.itemAt(6);
            const last = find("vault_lock_idle_minutes");
            if (!dlg.active) {
                dlg.requestActivate();
                return false;
            }
            expect(page.viewport.contentY > page.viewport.originY, "wheel did not scroll Application");
            last.nextItemInFocusChain(false).forceActiveFocus();
            page.viewport.contentY = page.viewport.originY;
            expect(!fullyVisible(last, page.viewport), "last field already visible at the top");
            press(Qt.Key_Tab);
            expect(last.activeFocus && fullyVisible(last, page.viewport), "Tab did not reveal the last field");
            dlg.height = openHeight;
        },
        () => {
            dlg.pageList.currentIndex = 0;
        },
        // A key press in the font size box is an edit: Apply becomes enabled, the config does not move.
        () => {
            const spin = find("font_size");
            spin.forceActiveFocus();
            press(Qt.Key_Up);
            press(Qt.Key_Up);
        },
        () => {
            expect(find("font_size").value === 2 && dlg.dirty && dlg.applyButton.enabled, "spin edit " + find("font_size").value);
            expect(stored().font_size === 0, "config changed before Apply");
            dlg.applyButton.click();
        },
        () => {
            expect(stored().font_size === 2 && !dlg.dirty && !dlg.applyButton.enabled, "Apply: " + stored().font_size);
            expect(applied === 1 && changed === 1, "applied " + applied + " configChanged " + changed);
        },
        // Environments: typing renames a row without rebuilding it, a new row takes its own
        // colour, and Apply stores both. The page is shown for the typing (keys go to the
        // shown page only; hidden pages are disabled).
        () => {
            dlg.pageList.currentIndex = 5;
        },
        () => {
            const env = dlg.pageStack.itemAt(5);
            button("Add label", env).click();
            env.rowList.positionViewAtIndex(0, ListView.Beginning);
        },
        () => {
            const env = dlg.pageStack.itemAt(5);
            expect(env.rowModel.count === 5, "added row " + env.rowModel.count);
            const field = env.rowList.itemAtIndex(0).children[0];
            expect(fullyVisible(field, env.rowList), "label name clipped in list of height " + env.rowList.height);
            const badge = find("environment_badge");
            expect(fullyVisible(badge, env), "label display options end at "
                + (badge.mapToItem(env, 0, 0).y + badge.height) + " in page of height " + env.height);
            field.forceActiveFocus();
            field.selectAll();
            Probe.key(dlg, Qt.Key_X, Qt.NoModifier, "X");
            Probe.key(dlg, Qt.Key_Y, Qt.NoModifier, "Y");
            env.colorIndex = 4;
            env.rowModel.setProperty(4, "color", "#112233");
            env.commit();
        },
        () => {
            const env = dlg.pageStack.itemAt(5);
            expect(env.rowList.itemAtIndex(0).children[0].text === "XY", "typed name " + env.rowList.itemAtIndex(0).children[0].text);
            expect(dlg.draft.environments[0].name === "XY" && dlg.draft.environments[4].color === "#112233", "draft " + JSON.stringify(dlg.draft.environments));
            env.rowList.itemAtIndex(0).children[2].click();
            env.rowList.itemAtIndex(1).children[2].click();
            dlg.applyButton.click();
        },
        () => {
            const envs = stored().environments;
            expect(envs.length === 5 && envs[0].name === "XY" && envs[0].id === "production" && envs[4].color === "#112233", "stored environments " + JSON.stringify(envs));
            expect(envs[0].ask_close === false && envs[1].ask_close === true && envs[4].ask_close === false, "stored label confirmations " + JSON.stringify(envs));
        },
        // Restore Defaults: pages back to defaults, dirty, config untouched until Apply / OK.
        () => {
            dlg.restoreButton.click();
        },
        () => {
            expect(find("font_size").value === 0 && dlg.dirty && dlg.applyButton.enabled, "restore");
            expect(stored().font_size === 2, "Restore Defaults saved");
            button("Cancel", dlg.contentItem).click();
        },
        // Cancel dropped the draft; reopening reads the config (2).
        () => {
            expect(!dlg.visible, "not closed");
            shell.shellActions.actions["settings.configure"].trigger();
        },
        () => {
            expect(dlg.visible && find("font_size").value === 2 && !dlg.dirty, "reopen " + find("font_size").value);
            // Unlimited scrollback greys the line count; Terminal page via the page list keys.
            dlg.pageList.forceActiveFocus();
            press(Qt.Key_Down);
        },
        () => {
            expect(dlg.pageList.currentIndex === 1 && dlg.pageStack.currentIndex === 1, "page keys");
            const page = dlg.pageStack.itemAt(1);
            const unlimited = find("scrollback_unlimited");
            reveal(unlimited, page);
            unlimited.click();
            reveal(find("shell"), page);
            find("shell").forceActiveFocus();
            find("shell").text = "/bin/zsh";
            find("shell").textEdited();
            dlg.pageList.currentIndex = 0;
            const scheme = find("color_scheme");
            scheme.activated(scheme.find("Solarized"));
            dlg.pageList.currentIndex = 0;
            const style = find("quick_style");
            const at = style.indexOfValue("Fusion");
            if (at >= 0) {
                style.currentIndex = at;
                style.activated(at);
            }
        },
        () => {
            expect(find("color_scheme").editText === "Solarized", "scheme text " + find("color_scheme").editText);
            expect(!find("embedded_pyte_history").enabled, "line count still enabled");
            if (find("quick_style").indexOfValue("Fusion") >= 0)
                expect(find("quick_style").currentValue === "Fusion" && find("style_restart_hint").visible, "style choice / restart hint");
            expect(dlg.dirty, "not dirty");
            dlg.okButton.click();
        },
        // OK applies (dirty) and closes.
        () => {
            expect(!dlg.visible, "OK did not close");
            expect(applied === 3 && changed === 3, "OK applied " + applied);
            const v = stored();
            expect(v.scrollback_unlimited === true && v.shell === "/bin/zsh" && v.color_scheme === "Solarized" && v.font_size === 2, "stored " + JSON.stringify(v));
            if (find("quick_style").indexOfValue("Fusion") >= 0) {
                expect(v.quick_style === "Fusion", "stored style " + v.quick_style);
                // A new style: OK asks whether to restart now ("No" keeps this process).
                expect(shell.restartBox.visible, "no restart question after OK");
                shell.restartBox.close();
            }
            shell.shellActions.actions["settings.configure"].trigger();
        },
        // OK without an edit applies nothing.
        () => {
            expect(dlg.visible && !dlg.dirty, "reopened dirty");
            dlg.okButton.click();
        },
        () => {
            expect(!dlg.visible && applied === 3, "clean OK applied " + applied);
            shell.shellActions.actions["settings.configure"].trigger();
        },
        () => {
            dlg.pageList.currentIndex = 6;
        },
        () => {
            const row = dlg.pageList.itemAtIndex(0);
            if (!row)
                return false;
            row.click();
            expect(dlg.pageStack.currentIndex === 0, "clicking Appearance did not switch pages");
            // Automatic under the KDE-style draft exposes its restart/follow-desktop hint.
            dlg.edit("quick_style", Qt.platform.os === "windows" ? "org.kde.breeze" : "org.kde.desktop");
            const theme = find("ui_theme");
            theme.forceActiveFocus();
            press(Qt.Key_Home);
            theme.popup.open();
        },
        () => {
            const theme = find("ui_theme");
            const row = theme.popup.opened ? theme.popup.contentItem.itemAtIndex(0) : null;
            if (!row)
                return false;
            // The mouse, not Home + Return: on Windows offscreen the keys do not reach the list.
            const at = row.mapToItem(null, row.width / 2, row.height / 2);
            Probe.click(row.Window.window, at.x, at.y, Qt.LeftButton, 1, Qt.NoModifier);
        },
        () => {
            expect(dlg.draft.ui_theme === "auto" && find("auto_theme_hint").visible, "selecting Automatic did not show its hint");
            press(Qt.Key_Escape);
        },
        () => {
            if (dlg.visible)
                return false;
            expect(stored().ui_theme !== "auto" || stored().quick_style !== dlg.draft.quick_style, "Escape saved the appearance draft");
            shell.shellActions.actions["settings.configure"].trigger();
            dlg.pageList.currentIndex = 0;
        },
        () => {
            if (!dlg.active) {
                dlg.requestActivate();
                return false;
            }
            const font = find("font_family");
            font.contentItem.forceActiveFocus();
            font.contentItem.selectAll();
            Probe.key(dlg, Qt.Key_M, Qt.NoModifier, "M");
            Probe.key(dlg, Qt.Key_O, Qt.NoModifier, "o");
            Probe.key(dlg, Qt.Key_N, Qt.NoModifier, "n");
            Probe.key(dlg, Qt.Key_O, Qt.NoModifier, "o");
            expect(dlg.draft.font_family === "Mono" && stored().font_family !== "Mono", "editable combo did not update only the draft");
            press(Qt.Key_Return);
        },
        () => {
            expect(!dlg.visible && stored().font_family === "Mono", "Enter in the font combo did not save and close");
            shell.shellActions.actions["settings.configure"].trigger();
            dlg.pageList.currentIndex = 1;
        },
        () => {
            if (!dlg.active) {
                dlg.requestActivate();
                return false;
            }
            const field = find("shell");
            field.forceActiveFocus();
            field.selectAll();
            Probe.key(dlg, Qt.Key_X, Qt.NoModifier, "x");
            expect(dlg.draft.shell === "x" && stored().shell === "/bin/zsh", "editing the shell did not update only the draft");
            press(Qt.Key_Return);
        },
        () => {
            expect(!dlg.visible && stored().shell === "x", "Enter in the shell field did not save and close");
            shell.shellActions.actions["settings.configure"].trigger();
            // Back to what tests/preferences_smoke.rs reads from the saved config.
            dlg.edit("shell", "/bin/zsh");
            dlg.ok();
            expect(stored().shell === "/bin/zsh", "shell not restored");
            shell.shellActions.actions["settings.configure"].trigger();
            dlg.pageList.currentIndex = 6;
        },
        // Application: the history spin box sits in the check boxes' column, its text after it.
        () => {
            const spin = find("quick_history_limit");
            const label = find("quick_history_label");
            const box = find("confirm_close");
            const x = item => item.mapToItem(dlg.contentItem, 0, 0).x;
            expect(label !== null && Math.abs(x(spin) - x(box)) <= 1 && x(label) > x(spin), "history row " + x(spin) + " " + (label ? x(label) : "no label") + " " + x(box));
            dlg.pageList.currentIndex = 0;
        },
        () => {
            const started = dlg.contentItem.grabToImage(result => {
                if (!result.saveToFile(shell.controller.smokeTestShot))
                    check.fail("cannot save the grab");
                console.info("termigator prefs smoke: done");
                Qt.exit(0);
            });
            if (!started)
                fail("grab not started");
        }
    ]

    Connections {
        target: check.dlg

        function onApplied() {
            ++check.applied;
        }
    }

    Connections {
        target: check.shell.controller

        function onConfigChanged() {
            ++check.changed;
        }
    }

    Timer {
        interval: 200
        repeat: true
        running: check.step < check.steps.length
        onTriggered: {
            try {
                if (check.steps[check.step]() === false) {
                    if (++check.waited > 50)
                        check.fail("timed out waiting for the dialog");
                    return;
                }
                check.waited = 0;
                ++check.step;
            } catch (e) {
                check.fail("step " + check.step + " threw: " + e);
            }
        }
    }
}
