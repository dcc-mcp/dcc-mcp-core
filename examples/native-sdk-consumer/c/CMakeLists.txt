cmake_minimum_required(VERSION 3.21)
project(dcc_mcp_ffi_c_consumer LANGUAGES C)

find_package(dcc_mcp_ffi CONFIG REQUIRED)

add_executable(dcc_mcp_ffi_c_consumer main.c)
set_target_properties(dcc_mcp_ffi_c_consumer PROPERTIES
  C_STANDARD 11
  C_STANDARD_REQUIRED YES
)
target_link_libraries(dcc_mcp_ffi_c_consumer PRIVATE dcc_mcp_ffi::dcc_mcp_ffi)

if(WIN32)
  add_custom_command(TARGET dcc_mcp_ffi_c_consumer POST_BUILD
    COMMAND "${CMAKE_COMMAND}" -E copy_if_different
      $<TARGET_RUNTIME_DLLS:dcc_mcp_ffi_c_consumer>
      "$<TARGET_FILE_DIR:dcc_mcp_ffi_c_consumer>"
    COMMAND_EXPAND_LISTS
    COMMENT "Staging dcc_mcp_ffi runtime DLL beside C consumer executable"
  )
endif()
