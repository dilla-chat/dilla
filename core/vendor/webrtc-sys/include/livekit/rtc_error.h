/*
 * Copyright 2025 LiveKit, Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

#pragma once

// DILLA PATCH: OwnedError / throw_error (core/vendor/README.md).
#include <exception>
#include <string>
#include <utility>

#include "api/rtc_error.h"
#include "rust/cxx.h"
#include "webrtc-sys/src/rtc_error.rs.h"

namespace livekit_ffi {

// DILLA PATCH (core/vendor/README.md): every webrtc-sys throw goes through throw_error.
// _HAS_EXCEPTIONS=0 (webrtc.ninja on Windows) makes std::runtime_error keep only a pointer to its
// message; a thrown temporary's text is freed before cxx copies it. This owns it.
class OwnedError final : public std::exception {
 public:
  explicit OwnedError(std::string message) : message_(std::move(message)) {}
  const char* what() const noexcept override { return message_.c_str(); }

 private:
  std::string message_;
};
[[noreturn]] inline void throw_error(std::string message) {
  throw OwnedError(std::move(message));
}

RtcError to_error(const webrtc::RTCError& error);
std::string serialize_error(
    const RtcError& error);  // to be used inside cxx::Exception msg

#ifdef LIVEKIT_TEST
rust::String serialize_deserialize();
#endif

}  // namespace livekit_ffi
