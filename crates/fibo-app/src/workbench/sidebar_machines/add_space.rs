//! Reach the workbench that owns a machine's spaces. The sidebar uses
//! the same chips, editor and menu with either workbench.
use super::*;
use fibo_remote::protocol as rp;

impl Workbench {
    /// The space this machine's rows are narrowed to; one that has since gone narrows
    /// nothing.
    pub(in crate::workbench) fn machine_space_of(&self, index: usize) -> Option<rp::Space> {
        let view = crate::sync::lock(&self.machines.get(index)?.view);
        let id = self.sidebar.filtered_space(Some(&view.spec.host))?;
        view.spaces.iter().find(|s| s.id == id).cloned()
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub fn visual_begin_add_machine_space(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = self.machine_host(index).expect("machine for the plus");
        self.new_space_on(Some(host), cx);
    }
    pub fn visual_machine_adds_spaces(&self, index: usize) -> bool {
        self.sidebar_owner(index).is_some()
    }
    /// Space `id` there, as its host lists it: its name and folder.
    pub fn visual_machine_space_named(&self, index: usize, id: &str) -> Option<(String, String)> {
        let view = crate::sync::lock(&self.machines.get(index)?.view);
        (view.spaces.iter())
            .find(|s| s.id == id)
            .map(|s| (s.name.clone(), s.cwd.clone()))
    }
}
