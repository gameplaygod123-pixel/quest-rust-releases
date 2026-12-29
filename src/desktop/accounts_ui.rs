use super::{egui, Color32, InstanceInfo, RichText, Vec2, GREEN, MUTED, PANEL, RED};
use crate::accounts::{self, Account};
use anyhow::{ensure, Context, Result};

fn is_rgs_email(value: &str) -> bool {
    value.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty()
            && !host.is_empty()
            && !host.contains('@')
            && !value.chars().any(|c| c.is_whitespace() || c.is_control())
    })
}

/// One explicit target. Never inherit the job list's multi-selection.
#[derive(Default)]
pub(super) struct AccountPage {
    index: Option<i32>,
    saved: Option<Account>,
    draft: Option<Account>,
    deleting: bool,
    notice: Option<(Color32, String)>,
}

impl AccountPage {
    fn select(&mut self, index: i32) {
        self.reset(index, accounts::load(index));
    }

    fn reset(&mut self, index: i32, loaded: Result<Option<Account>>) {
        *self = Self::default();
        self.index = Some(index);
        match loaded {
            Ok(saved) => {
                self.saved = saved;
                if let Some(account) = &mut self.saved {
                    accounts::wipe(&mut account.password);
                }
                self.draft = Some(Account {
                    id: self
                        .saved
                        .as_ref()
                        .map_or_else(String::new, |a| a.id.clone()),
                    password: String::new(),
                    enabled: self.saved.as_ref().is_some_and(|a| a.enabled),
                });
            }
            Err(error) => self.notice = Some((RED, error.to_string())),
        }
    }

    fn save(&mut self, index: i32) -> Result<()> {
        let draft = self.draft.as_ref().context("กรุณาเลือกจอ")?;
        ensure!(
            is_rgs_email(&draft.id),
            "กรุณากรอกอีเมล RGS ID ให้ถูกต้อง เช่น name@example.com"
        );
        if draft.password.is_empty() {
            ensure!(
                self.saved.as_ref().is_some_and(|s| s.id == draft.id),
                "กรุณากรอกรหัสผ่านสำหรับอีเมลนี้"
            );
            // Reload only for reuse and never put a saved password in the editor.
            let mut stored = accounts::load(index)?
                .filter(|s| s.id == draft.id)
                .context("บัญชีที่บันทึกไว้เปลี่ยนไป กดโหลดใหม่ก่อนบันทึก")?;
            stored.enabled = draft.enabled;
            accounts::save(index, &stored)?;
        } else {
            accounts::save(index, draft)?;
        }
        let status = if draft.enabled {
            "เปิด"
        } else {
            "ปิด"
        };
        self.select(index);
        if self.notice.is_none() {
            self.notice = Some((GREEN, format!("บันทึกจอ {index} แล้ว • {status}ล็อกอินอัตโนมัติ")));
        }
        Ok(())
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, devices: &[InstanceInfo]) {
        egui::Frame::new()
            .fill(PANEL)
            .inner_margin(egui::Margin::same(12))
            .corner_radius(9)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let label = |d: &InstanceInfo| {
                    let status = if d.running {
                        "เปิดอยู่"
                    } else {
                        "ปิดอยู่"
                    };
                    format!("จอ {}  •  {status}  •  {}", d.index, d.name)
                };
                let device = devices.iter().find(|d| Some(d.index) == self.index);
                if device.is_none() && self.index.is_some() {
                    *self = Self::default();
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new("จอ MuMu").strong());
                    let mut choice = self.index;
                    egui::ComboBox::from_id_salt("account-device")
                        .width((ui.available_width() - 80.0).clamp(140.0, 320.0))
                        .selected_text(device.map_or_else(|| "เลือกจอ…".into(), label))
                        .truncate()
                        .show_ui(ui, |ui| {
                            for device in devices {
                                ui.selectable_value(&mut choice, Some(device.index), label(device));
                            }
                        });
                    if let Some(index) = choice {
                        if choice != self.index || ui.button("โหลดใหม่").clicked() {
                            self.select(index);
                        }
                    }
                });
                ui.separator();
                if let Some(index) = self.index {
                    if self.deleting {
                        self.confirm_delete(ui, index);
                    } else if self.draft.is_some() {
                        self.form(ui, index);
                    }
                } else if devices.is_empty() {
                    ui.label("ยังไม่พบจอ MuMu กดรีเฟรชในรายการด้านซ้าย");
                } else {
                    ui.label("เลือกจอเพื่อเพิ่มหรือแก้ไขอีเมล RGS ID และรหัสผ่านของจอนั้น");
                }
                if let Some((color, text)) = &self.notice {
                    ui.colored_label(*color, text);
                }
                ui.label(
                    RichText::new("เก็บใน Windows Credential Manager เฉพาะผู้ใช้ Windows นี้บนเครื่องนี้")
                        .size(13.0)
                        .color(MUTED),
                );
            });
    }

    fn form(&mut self, ui: &mut egui::Ui, index: i32) {
        let Some(draft) = &mut self.draft else { return };
        let mut changed = false;
        ui.columns(2, |cols| {
            cols[0].label("อีเมล RGS ID");
            cols[1].label("รหัสผ่าน");
            changed |= field(&mut cols[0], &mut draft.id, "name@example.com", false);
            let hint = if self.saved.as_ref().is_some_and(|s| s.id == draft.id) {
                "เว้นว่างเพื่อใช้รหัสเดิม"
            } else {
                "กรอกรหัสผ่าน"
            };
            changed |= field(&mut cols[1], &mut draft.password, hint, true);
        });
        changed |= ui
            .checkbox(&mut draft.enabled, "ล็อกอินอัตโนมัติเมื่อรีจอยด้วย RGS ID เท่านั้น")
            .changed();
        ui.label(
            RichText::new("สำหรับผู้มีอายุ 18 ปีขึ้นไปที่ยอมรับเงื่อนไขของเกมแล้ว")
                .size(13.0)
                .color(MUTED),
        );
        if draft.enabled {
            ui.label("ถ้ายังอยู่ที่ฟอร์มเดิม บอทจะกด Log in ทุก 3 นาทีโดยไม่พิมพ์ทับ");
        }
        if changed {
            self.notice = None;
        }
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new(format!("บันทึกจอ {index}")).strong())
                        .fill(Color32::from_rgb(39, 95, 78))
                        .min_size(Vec2::new(120.0, 30.0)),
                )
                .clicked()
            {
                if let Err(error) = self.save(index) {
                    self.notice = Some((RED, error.to_string()));
                }
            }
            if self.saved.is_some() && ui.button(RichText::new("ลบข้อมูลที่บันทึก").color(RED)).clicked()
            {
                self.notice = None;
                self.deleting = true;
            }
        });
    }

    fn confirm_delete(&mut self, ui: &mut egui::Ui, index: i32) {
        ui.label(format!(
            "ลบอีเมล RGS ID และรหัสผ่านของจอ {index} ออกจากเครื่องนี้หรือไม่?"
        ));
        ui.label(RichText::new("บัญชีในเกมจะยังอยู่ตามเดิม").color(MUTED));
        ui.horizontal(|ui| {
            if ui.button("ยกเลิก").clicked() {
                self.deleting = false;
                self.notice = None;
            }
            if ui.button(RichText::new("ยืนยันลบข้อมูล").color(RED)).clicked()
            {
                match accounts::delete(index) {
                    Ok(()) => {
                        self.select(index);
                        if self.notice.is_none() {
                            self.notice = Some((GREEN, format!("ลบข้อมูลจอ {index} แล้ว")));
                        }
                    }
                    Err(error) => self.notice = Some((RED, error.to_string())),
                }
            }
        });
    }
}

fn field(ui: &mut egui::Ui, value: &mut String, hint: &'static str, password: bool) -> bool {
    let mut edit = egui::TextEdit::singleline(value)
        .hint_text(hint)
        .desired_width(f32::INFINITY)
        .margin(egui::Margin::symmetric(7, 5))
        .password(password)
        .show(ui);
    // egui stores undo snapshots even for password fields. Do not let a later
    // edit (possibly for another device) resurrect an earlier entry.
    edit.state.clear_undoer();
    edit.response.changed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_requires_one_at_sign_and_no_spaces() {
        for invalid in [
            "",
            "demo",
            "@host",
            "name@",
            "name@@host",
            " name@host",
            "name@ho st",
            "name@host\n",
            "name\0@host",
        ] {
            assert!(!is_rgs_email(invalid));
        }
        assert!(is_rgs_email("demo+test@example.com"));
        assert!(is_rgs_email("user@host"));
    }

    #[test]
    fn switching_devices_drops_the_draft_and_never_prefills_passwords() {
        let mut page = AccountPage::default();
        page.reset(
            2,
            Ok(Some(Account {
                id: "demo@example.com".into(),
                password: "example".into(),
                enabled: true,
            })),
        );
        let draft = page.draft.as_mut().unwrap();
        assert!(draft.id == "demo@example.com" && draft.enabled && draft.password.is_empty());
        assert!(page.saved.as_ref().unwrap().password.is_empty());
        draft.password.push_str("unsaved");
        page.deleting = true;
        page.reset(5, Ok(None));
        let draft = page.draft.as_ref().unwrap();
        assert!(!page.deleting && page.saved.is_none());
        assert!(!draft.enabled && draft.id.is_empty() && draft.password.is_empty());
    }
}
