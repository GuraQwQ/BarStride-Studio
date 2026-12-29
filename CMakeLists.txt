cmake_minimum_required(VERSION 3.22)
project(BarStrideStudio VERSION 0.1.0 LANGUAGES C CXX)

# v3.2.0 的模块目录可单独接入，示例程序由上游工程维护。
set(TRACKTION_SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/.barstride/tracktion" CACHE PATH
    "Tracktion Engine 源码目录，包含配套的 JUCE 子模块")
if(NOT EXISTS "${TRACKTION_SOURCE_DIR}/modules/juce/CMakeLists.txt")
    message(FATAL_ERROR "请先运行 install.ps1 准备音频引擎源码依赖")
endif()

# 同步离线采样加载，并让录制预备拍使用当前拍号图。
find_package(Git REQUIRED)
function(apply_audio_patch directory tracktion_patch)
    set(patch_path "${CMAKE_CURRENT_SOURCE_DIR}/cmake/${tracktion_patch}.patch")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${patch_path}")
    execute_process(COMMAND "${GIT_EXECUTABLE}" apply --ignore-space-change --reverse --check "${patch_path}"
        WORKING_DIRECTORY "${directory}" RESULT_VARIABLE patch_applied ERROR_QUIET)
    if(NOT patch_applied EQUAL 0)
        if(tracktion_patch STREQUAL "tracktion-fourosc-bend")
            # 弯音补丁依赖已有的分通道表情实现，两者修改同一段代码。
            apply_audio_patch("${directory}" tracktion-fourosc-midi)
        endif()
        execute_process(COMMAND "${GIT_EXECUTABLE}" apply --ignore-space-change "${patch_path}"
            WORKING_DIRECTORY "${directory}" COMMAND_ERROR_IS_FATAL ANY)
    endif()
endfunction()

apply_audio_patch("${TRACKTION_SOURCE_DIR}/modules/juce" juce-vst3)
apply_audio_patch("${TRACKTION_SOURCE_DIR}/modules/juce" juce-vst3-sdk)
foreach(patch IN ITEMS tracktion-sampler tracktion-count-in tracktion-midi-input tracktion-live-midi tracktion-midi-cache tracktion-fourosc-delay tracktion-fourosc-bend tracktion-fourosc-buffer tracktion-fourosc-phase tracktion-fourosc-voice tracktion-oscillator-memory tracktion-vst3 tracktion-render-offset tracktion-offline-warmup tracktion-wave-routing tracktion-record-tail tracktion-record-start)
    apply_audio_patch("${TRACKTION_SOURCE_DIR}" ${patch})
endforeach()

add_subdirectory("${TRACKTION_SOURCE_DIR}/modules/juce" juce EXCLUDE_FROM_ALL)
juce_set_vst3_sdk_path("${CMAKE_CURRENT_SOURCE_DIR}/.barstride/vst3sdk")
add_subdirectory("${TRACKTION_SOURCE_DIR}/modules" tracktion EXCLUDE_FROM_ALL)

set(SFIZZ_SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/.barstride/sfizz-1.2.3" CACHE PATH "sfizz 音频引擎源码目录")
if(NOT EXISTS "${SFIZZ_SOURCE_DIR}/src/sfizz.h")
    message(FATAL_ERROR "请先运行 install.ps1 -AudioOnly 准备 sfizz")
endif()
# 工程鼓垫按命中的力度层轮替，循环交叉淡化以显式源帧为准。
apply_audio_patch("${SFIZZ_SOURCE_DIR}" sfizz-pads)
apply_audio_patch("${SFIZZ_SOURCE_DIR}" sfizz-cycle)
# Windows 采用随附的 UTF-8 文件系统，生成头沿用归档的 LF，避免重装覆盖已配置文件。
apply_audio_patch("${SFIZZ_SOURCE_DIR}" sfizz-windows-utf8)
set(SFIZZ_JACK OFF CACHE BOOL "构建 sfizz JACK 客户端")
set(SFIZZ_RENDER OFF CACHE BOOL "构建 sfizz 独立渲染程序")
set(SFIZZ_SHARED OFF CACHE BOOL "构建 sfizz 共享库")
set(ENABLE_LTO OFF CACHE BOOL "启用 sfizz LTO")
add_subdirectory("${SFIZZ_SOURCE_DIR}" sfizz EXCLUDE_FROM_ALL)
if(MSVC)
    # sfizz 1.2.3 默认使用静态 CRT，内嵌时统一为宿主的动态 CRT。
    function(use_host_crt directory)
        get_property(targets DIRECTORY "${directory}" PROPERTY BUILDSYSTEM_TARGETS)
        foreach(target IN LISTS targets)
            set_property(TARGET "${target}" PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>DLL")
        endforeach()
        get_property(children DIRECTORY "${directory}" PROPERTY SUBDIRECTORIES)
        foreach(child IN LISTS children)
            use_host_crt("${child}")
        endforeach()
    endfunction()
    use_host_crt("${SFIZZ_SOURCE_DIR}")
endif()

set(SIGNALSMITH_SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/.barstride/signalsmith" CACHE PATH "Signalsmith 音频处理源码目录")
if(NOT EXISTS "${SIGNALSMITH_SOURCE_DIR}/stretch/signalsmith-stretch.h" OR
   NOT EXISTS "${SIGNALSMITH_SOURCE_DIR}/signalsmith-linear/stft.h")
    message(FATAL_ERROR "请先运行 install.ps1 -AudioOnly 准备 Signalsmith")
endif()

add_library(music_agent_engine SHARED src/studio/tracktion.cpp src/studio/stretch.cpp)
target_include_directories(music_agent_engine PRIVATE "${SIGNALSMITH_SOURCE_DIR}")
target_compile_features(music_agent_engine PRIVATE cxx_std_20)
target_compile_definitions(music_agent_engine PRIVATE JUCE_USE_CURL=0 JUCE_WEB_BROWSER=0
    JUCE_PLUGINHOST_VST3=1 JUCE_STANDALONE_APPLICATION=0)
target_link_libraries(music_agent_engine PRIVATE tracktion::tracktion_engine sfizz::static sfizz::parser absl::flat_hash_map)
if(MSVC)
    target_compile_options(music_agent_engine PRIVATE /utf-8 /bigobj)
endif()
