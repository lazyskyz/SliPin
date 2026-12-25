//! 便签场景：把一组便签的颜色 / 位置 / 大小 / 置顶 / 锁定状态存成快照，
//! 一键恢复（托盘菜单 + Ctrl+Alt+1~4）。
//!
//! 场景按便签 id 引用具体便签（而非内容）——便签被删除后恢复时静默跳过。
//! 每组最多 9 张，最多 4 组，对应四个快捷键。
//! 快照存 exe 同目录的 `scenes.yaml`，与便签数据分离。

use crate::note::{Mode, Note, NoteColor};
use serde::{Deserialize, Serialize};

/// 最多 4 组场景（对应 Ctrl+Alt+1~4）。
pub const MAX_SCENE_GROUPS: usize = 4;
/// 每组最多 9 张便签。
pub const MAX_SCENE_ITEMS: usize = 9;

/// 单张便签在某场景里的状态快照。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneItem {
    pub id: String,
    pub color: NoteColor,
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub locked: bool,
    pub topmost: bool,
}

impl SceneItem {
    pub fn from_note(n: &Note) -> Self {
        Self {
            id: n.id.clone(),
            color: n.color,
            pos: n.pos,
            size: n.size,
            locked: n.locked,
            topmost: n.topmost,
        }
    }
}

/// 一个场景组：名称 + 最多 9 张便签快照。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneGroup {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub items: Vec<SceneItem>,
}

impl Default for SceneGroup {
    fn default() -> Self {
        Self { name: String::new(), items: Vec::new() }
    }
}

/// 场景配置：最多 4 组。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SceneConfig {
    #[serde(default)]
    pub groups: Vec<SceneGroup>,
}

impl SceneConfig {
    /// 显示名：空名回退为「场景 N」。
    pub fn display_name(&self, i: usize) -> String {
        match self.groups.get(i) {
            Some(g) if !g.name.trim().is_empty() => g.name.clone(),
            _ => crate::i18n::fmt("场景 {}", &[&(i + 1)]),
        }
    }

    /// 确保至少有 n 个组（不足补空组），不超过 MAX_SCENE_GROUPS。
    pub fn ensure_groups(&mut self, n: usize) {
        while self.groups.len() < n.min(MAX_SCENE_GROUPS) {
            self.groups.push(SceneGroup::default());
        }
    }
}

/// 按 ids 从当前便签集合生成快照：只取存在的便签，最多 MAX_SCENE_ITEMS 张。
/// ids 的顺序即场景内的顺序；重复 id 去重。
pub fn snapshot(notes: &[Note], ids: &[String]) -> Vec<SceneItem> {
    let mut seen = std::collections::HashSet::new();
    ids.iter()
        .filter(|id| seen.insert(id.as_str()))
        .filter_map(|id| notes.iter().find(|n| &n.id == id))
        .take(MAX_SCENE_ITEMS)
        .map(SceneItem::from_note)
        .collect()
}

/// 把一张便签的快照加入/移出场景组（右键菜单「添加到场景」的核心逻辑）。
/// 已在组内 → 移出；不在且未满 → 加入；不在且已满 → 不变。
/// 返回是否发生了变化，供调用方决定是否写盘。
pub fn toggle_item_in_group(group: &mut SceneGroup, item: &SceneItem) -> bool {
    if let Some(pos) = group.items.iter().position(|it| it.id == item.id) {
        group.items.remove(pos);
        return true;
    }
    if group.items.len() < MAX_SCENE_ITEMS {
        group.items.push(item.clone());
        return true;
    }
    false
}

/// 把场景快照应用到便签集合：按 id 找到便签，恢复状态并取消隐藏。
/// 返回实际恢复的张数；已删除的便签（id 找不到）静默跳过。
pub fn apply(notes: &mut [Note], items: &[SceneItem]) -> usize {
    let mut restored = 0;
    for it in items {
        if let Some(n) = notes.iter_mut().find(|n| n.id == it.id) {
            n.color = it.color;
            n.pos = it.pos;
            n.size = it.size;
            n.locked = it.locked;
            n.topmost = it.topmost;
            n.hidden = false;
            n.needs_geometry = true;
            n.mode = Mode::Display;
            restored += 1;
        }
    }
    restored
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::Note;

    fn note(id: &str, color: NoteColor, pos: [f32; 2], locked: bool, topmost: bool) -> Note {
        let mut n = Note::new(id.to_owned(), color, pos);
        n.locked = locked;
        n.topmost = topmost;
        n
    }

    #[test]
    fn snapshot_filters_missing_and_caps_at_nine() {
        let notes: Vec<Note> = (0..11)
            .map(|i| note(&format!("n{i}"), NoteColor::Yellow, [i as f32, i as f32], false, false))
            .collect();
        let mut ids: Vec<String> = (0..11).map(|i| format!("n{i}")).collect();
        ids.push("missing".to_owned());
        ids.push("n0".to_owned()); // 重复
        let snap = snapshot(&notes, &ids);
        assert_eq!(snap.len(), MAX_SCENE_ITEMS, "最多 9 张");
        assert_eq!(snap[0].id, "n0");
        assert!(!snap.iter().any(|s| s.id == "missing"), "不存在的便签不入快照");
        assert_eq!(snap.iter().filter(|s| s.id == "n0").count(), 1, "重复 id 去重");
    }

    #[test]
    fn snapshot_captures_all_visual_state() {
        let notes = vec![note("a", NoteColor::Blue, [12.0, 34.0], true, false)];
        let snap = snapshot(&notes, &["a".to_owned()]);
        assert_eq!(snap[0].color, NoteColor::Blue);
        assert_eq!(snap[0].pos, [12.0, 34.0]);
        assert!(snap[0].locked);
        assert!(!snap[0].topmost);
    }

    #[test]
    fn apply_restores_state_and_unhides() {
        let mut notes = vec![note("a", NoteColor::Yellow, [1.0, 1.0], false, false)];
        notes[0].hidden = true;
        notes[0].color = NoteColor::Green;
        notes[0].pos = [99.0, 99.0];
        notes[0].size = [500.0, 400.0];
        let snap = vec![SceneItem {
            id: "a".to_owned(),
            color: NoteColor::Purple,
            pos: [50.0, 60.0],
            size: [300.0, 200.0],
            locked: true,
            topmost: false,
        }];
        let count = apply(&mut notes, &snap);
        assert_eq!(count, 1);
        assert_eq!(notes[0].color, NoteColor::Purple);
        assert_eq!(notes[0].pos, [50.0, 60.0]);
        assert_eq!(notes[0].size, [300.0, 200.0]);
        assert!(notes[0].locked);
        assert!(!notes[0].hidden, "恢复后取消隐藏");
        assert!(notes[0].needs_geometry, "恢复后需要重新应用窗口几何");
    }

    #[test]
    fn apply_skips_deleted_notes() {
        let mut notes = vec![note("a", NoteColor::Yellow, [1.0, 1.0], false, false)];
        let snap = vec![
            SceneItem::from_note(&notes[0]),
            SceneItem {
                id: "gone".to_owned(),
                color: NoteColor::Blue,
                pos: [0.0, 0.0],
                size: [1.0, 1.0],
                locked: false,
                topmost: false,
            },
        ];
        assert_eq!(apply(&mut notes, &snap), 1, "已删除的便签跳过");
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn toggle_item_adds_removes_and_respects_cap() {
        let n = note("a", NoteColor::Blue, [12.0, 34.0], true, false);
        let item = SceneItem::from_note(&n);
        let mut group = SceneGroup::default();

        // 不在组内 → 加入
        assert!(toggle_item_in_group(&mut group, &item));
        assert_eq!(group.items.len(), 1);
        assert_eq!(group.items[0].id, "a");
        assert!(group.items[0].locked);

        // 已在组内 → 移出
        assert!(toggle_item_in_group(&mut group, &item));
        assert!(group.items.is_empty());

        // 满 9 张 → 新便签加不进去
        for i in 0..MAX_SCENE_ITEMS {
            let m = note(&format!("m{i}"), NoteColor::Yellow, [0.0, 0.0], false, false);
            group.items.push(SceneItem::from_note(&m));
        }
        let extra = SceneItem::from_note(&note("extra", NoteColor::Purple, [0.0, 0.0], false, false));
        assert!(!toggle_item_in_group(&mut group, &extra));
        assert_eq!(group.items.len(), MAX_SCENE_ITEMS);

        // 满员时组内已有的仍能移出（加入/移出用同一入口）
        let first = group.items[0].clone();
        assert!(toggle_item_in_group(&mut group, &first));
        assert_eq!(group.items.len(), MAX_SCENE_ITEMS - 1);
    }

    #[test]
    fn display_name_falls_back_when_empty() {
        let mut cfg = SceneConfig::default();
        cfg.ensure_groups(4);
        assert_eq!(cfg.display_name(0), "场景 1");
        cfg.groups[0].name = "  工作  ".to_owned();
        assert_eq!(cfg.display_name(0), "  工作  ");
        cfg.groups[1].name = "写作".to_owned();
        assert_eq!(cfg.display_name(1), "写作");
    }

    #[test]
    fn ensure_groups_caps_at_four() {
        let mut cfg = SceneConfig::default();
        cfg.ensure_groups(9);
        assert_eq!(cfg.groups.len(), MAX_SCENE_GROUPS);
    }
}
