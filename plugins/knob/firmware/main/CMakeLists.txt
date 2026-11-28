idf_component_register(SRCS "main.c" "board.c" "frame.c" "proto.c" "ui.c"
                       INCLUDE_DIRS "."
                       REQUIRES driver esp_lcd esp_timer esp_app_format esp_driver_usb_serial_jtag json
                       EMBED_FILES "fonts/Montserrat-Medium.ttf" "fonts/Montserrat-SemiBold.ttf")
