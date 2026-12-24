//! Snapshot tests for kinds of handlers: built-in handlers, handlers with type parameters, the
//! capabilities in the fields of handlers, handler
//! members, handlers of several effects, and the calls an operation's implementation makes after
//! resume.

mod builtin;
mod field_capability;
mod generic;
mod member;
mod multi_effect;
mod resume;
