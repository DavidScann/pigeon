//! Stands in for `wires.rs` where there is no GStreamer: calls go on in the browser there.

use futures::channel::mpsc::UnboundedSender;
use gpui::RenderImage;
use messenger_call::live::Live;
use std::{sync::Arc, time::Instant};

pub const WORKS: bool = false;

pub trait Line: Send + Sync {}
impl Line for Live {}

#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(dead_code, reason = "nothing here tells of anything")]
pub enum Sign { Theirs, Mine, NoSound, NoCamera }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone { Rings, Waits }

pub struct Sound;
impl Sound {
    pub fn of_call(_: &Arc<dyn Line>, _: bool, _: bool, _: UnboundedSender<Sign>) -> Option<Self> { None }
    pub fn tone(_: Tone) -> Option<Self> { None }
}

pub fn found() -> crate::devices::Found { crate::devices::Found::default() }

pub type Slot = ();
pub fn taken(_: &Slot) -> Option<Arc<RenderImage>> { None }

pub struct Camera { pub mine: Slot, pub many: usize, pub name: String }
impl Camera {
    pub fn open(_: Option<&str>, _: bool, _: &Arc<dyn Line>, _: Instant, _: UnboundedSender<Sign>) -> Option<Self> { None }
    pub fn send(&self) {}
}

pub struct Pictures;
impl Pictures {
    pub fn watch(_: &Arc<dyn Line>, _: UnboundedSender<Sign>) -> Option<Self> { None }
    pub fn taken(&self) -> Vec<(Arc<str>, Arc<RenderImage>)> { Vec::new() }
}

#[cfg(feature = "demo")]
pub struct Mirror;
#[cfg(feature = "demo")]
impl Mirror { pub fn of(_: Vec<Arc<str>>) -> Self { Self } }
#[cfg(feature = "demo")]
impl Line for Mirror {}
