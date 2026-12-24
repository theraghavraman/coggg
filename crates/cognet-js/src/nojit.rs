//! In place of machine code where there is none: nothing is ever hot.

use crate::code::Cache;
use crate::heap::Marker;
use crate::run::Flow;
use crate::value::{ObjId, Value};
use crate::vm::{Res, Vm};

#[derive(Debug, Default)]
pub struct CodeJit;

impl CodeJit {
    #[inline(always)]
    pub fn round(&self) -> bool {
        false
    }
    #[inline(always)]
    pub fn called(&self) -> bool {
        false
    }
    #[inline(always)]
    pub fn seen(&self, _: u32, _: Cache) {}
    pub fn callable(&self, _: bool, _: bool, _: u32) {}
    pub fn trace(&self, _: &mut Marker) {}
}

#[derive(Default)]
pub struct Jit {
    pub back: usize,
}

impl Jit {
    pub fn turn_off(&mut self) {}
    pub fn is_on(&self) -> bool {
        false
    }
    pub fn trace(&self, _: &mut Marker) {}
    pub fn swap_known(&mut self, _: &mut KnownList) {}
}

pub type KnownList = ();
pub fn trace_known(_: &KnownList, _: &mut Marker) {}

impl Vm {
    pub(crate) fn note_known(&mut self) {}
    pub(crate) fn hot(&mut self, _: usize) -> Option<usize> {
        None
    }
    pub(crate) fn run_native(&mut self, _: usize) -> Res<Flow> {
        Ok(Flow::Reload)
    }
    pub(crate) fn run_back(&mut self, _: usize) -> Res<Flow> {
        Ok(Flow::Reload)
    }
    pub(crate) fn unpin(&mut self) {}
    #[inline(always)]
    pub(crate) fn call_quick(&mut self, _: ObjId, _: usize, _: usize) -> Option<Res<Value>> {
        None
    }
    #[inline(always)]
    pub(crate) fn quick_entry(&mut self) -> Option<usize> {
        None
    }
    #[inline(always)]
    pub(crate) fn odd(&mut self, _: usize) {}
}
