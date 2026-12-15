# Loaded before SDL declares its C/C++ project. On non-MSVC systems this
# setting is ignored. MultiThreaded is /MT, also for Rust debug builds.
set(CMAKE_POLICY_DEFAULT_CMP0091 NEW CACHE STRING "Enable MSVC runtime selection")
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded" CACHE STRING "Static MSVC runtime" FORCE)
