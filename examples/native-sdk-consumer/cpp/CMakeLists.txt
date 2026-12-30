cmake_minimum_required(VERSION 3.21)
project(dcc_mcp_ffi_cpp_consumer LANGUAGES CXX)

find_package(dcc_mcp_ffi CONFIG REQUIRED)

add_executable(dcc_mcp_ffi_cpp_consumer main.cpp)
set_target_properties(dcc_mcp_ffi_cpp_consumer PROPERTIES
  CXX_STANDARD 17
  CXX_STANDARD_REQUIRED YES
)
target_link_libraries(dcc_mcp_ffi_cpp_consumer PRIVATE dcc_mcp_ffi::dcc_mcp_ffi)

if(WIN32)
  add_custom_command(TARGET dcc_mcp_ffi_cpp_consumer POST_BUILD
    COMMAND "${CMAKE_COMMAND}" -E copy_if_different
      $<TARGET_RUNTIME_DLLS:dcc_mcp_ffi_cpp_consumer>
      "$<TARGET_FILE_DIR:dcc_mcp_ffi_cpp_consumer>"
    COMMAND_EXPAND_LISTS
    COMMENT "Staging dcc_mcp_ffi runtime DLL beside C++ consumer executable"
  )
endif()
