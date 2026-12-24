cmake_minimum_required(VERSION 3.16)
project(holosmith_dictation_worker LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(HOLOSMITH_WHISPER_DIR "/src/whisper/whisper.cpp" CACHE PATH
    "Path to the whisper.cpp source tree used by the dictation worker")
if(NOT EXISTS "${HOLOSMITH_WHISPER_DIR}/CMakeLists.txt")
  message(FATAL_ERROR "whisper.cpp not found at ${HOLOSMITH_WHISPER_DIR}; pass -DHOLOSMITH_WHISPER_DIR=<path>")
endif()

set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
add_subdirectory("${HOLOSMITH_WHISPER_DIR}" "${CMAKE_CURRENT_BINARY_DIR}/whisper.cpp" EXCLUDE_FROM_ALL)

# Select the one backend compile macro from the ggml/whisper.cpp backend options selected for this build:
# GGML_VULKAN -> VULKAN, GGML_HIP -> ROCM, neither -> CPU. A caller may also spell HOLOSMITH_DICTATION_BACKEND
# (CPU, VULKAN or ROCM), but it must agree with the ggml options; a GPU build that compiles the CPU worker (or vice
# versa) fails configure instead of producing an image whose worker always refuses startup with backend-mismatch.
if(GGML_VULKAN AND GGML_HIP)
  message(FATAL_ERROR "enable only one of GGML_VULKAN or GGML_HIP for the dictation worker")
elseif(GGML_VULKAN)
  set(_hs_dictation_derived_backend "VULKAN")
elseif(GGML_HIP)
  set(_hs_dictation_derived_backend "ROCM")
else()
  set(_hs_dictation_derived_backend "CPU")
endif()

set(HOLOSMITH_DICTATION_BACKEND "" CACHE STRING
    "Compiled dictation worker backend: CPU, VULKAN or ROCM (empty derives from GGML_VULKAN/GGML_HIP)")
if(HOLOSMITH_DICTATION_BACKEND STREQUAL "")
  set(_hs_dictation_backend "${_hs_dictation_derived_backend}")
else()
  string(TOUPPER "${HOLOSMITH_DICTATION_BACKEND}" _hs_dictation_backend)
  if(NOT "${_hs_dictation_backend}" STREQUAL "${_hs_dictation_derived_backend}")
    message(FATAL_ERROR
      "HOLOSMITH_DICTATION_BACKEND=${HOLOSMITH_DICTATION_BACKEND} does not match the ggml backend selection "
      "(GGML_VULKAN=${GGML_VULKAN}, GGML_HIP=${GGML_HIP} -> ${_hs_dictation_derived_backend})")
  endif()
endif()
set(_hs_dictation_macro "HOLOSMITH_DICTATION_BACKEND_${_hs_dictation_backend}")

if("${CMAKE_CXX_FLAGS}" MATCHES "HOLOSMITH_DICTATION_BACKEND_(CPU|VULKAN|ROCM)")
  if(NOT "${CMAKE_MATCH_1}" STREQUAL "${_hs_dictation_backend}")
    message(FATAL_ERROR
      "CMAKE_CXX_FLAGS defines HOLOSMITH_DICTATION_BACKEND_${CMAKE_MATCH_1}, which does not match the selected "
      "worker backend ${_hs_dictation_backend}")
  endif()
endif()

# The worker must be installed and copied as /usr/local/bin/holosmith-dictation-worker by the image build. A GPU
# target smoke without a usable GPU device must see the structured model-load-failed init error and nonzero exit,
# never a ready line.
add_executable(dictation_worker main.cpp)
set_target_properties(dictation_worker PROPERTIES OUTPUT_NAME "holosmith-dictation-worker")
target_include_directories(dictation_worker PRIVATE "${HOLOSMITH_WHISPER_DIR}")
target_compile_definitions(dictation_worker PRIVATE ${_hs_dictation_macro})
target_link_libraries(dictation_worker PRIVATE whisper)
install(TARGETS dictation_worker RUNTIME DESTINATION bin)
