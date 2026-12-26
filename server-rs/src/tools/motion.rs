use crate::effectcraft::add_motion_graphic_in_project;
use crate::effectcraft_lifecycle::{
    add_stinger_transition_in_project, sync_motion_graphics_in_project,
    update_motion_graphic_in_project,
};
use crate::error::AppResult;
use crate::mlt::{norm_path, MltProject};
use serde_json::Value;

pub(super) fn add_motion_graphic(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let proj_path = norm_path(&proj.path);
    add_motion_graphic_in_project(proj, &proj_path, args)
}

pub(super) fn update_motion_graphic(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let proj_path = norm_path(&proj.path);
    update_motion_graphic_in_project(proj, &proj_path, args)
}

pub(super) fn add_stinger_transition(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let proj_path = norm_path(&proj.path);
    add_stinger_transition_in_project(proj, &proj_path, args)
}

pub(super) fn sync_motion_graphics(proj: &mut MltProject, args: &Value) -> AppResult<Value> {
    let proj_path = norm_path(&proj.path);
    sync_motion_graphics_in_project(proj, &proj_path, args)
}
