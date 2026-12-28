# Changelog
All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Timer cancellation: [`Timer::add`](https://docs.rs/naive-timer/latest/naive_timer/struct.Timer.html#method.add)
  now returns a `TimerHandle`, and `Timer::cancel` removes the entry
  eagerly so the callback never fires.

### Changed

- **Breaking**: `Timer::add` returns `TimerHandle` instead of `()`.

## [0.2.0] - 2021-08-08

### Changed

- Replace `BTreeMap` with `BinaryHeap`, which is better in terms of cache locality.

## [0.1.0] - 2020-06-24

### Added

- A `BTreeMap`-based naive timer.
