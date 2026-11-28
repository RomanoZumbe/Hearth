"""Constants for the Hearth integration."""

DOMAIN = "hearth"
MANUFACTURER = "Hearth"

CONF_SSL = "ssl"
CONF_SERVER_ID = "server_id"

DEFAULT_PORT = 9330
APP_NAME = "Home Assistant"

# Events fired on Home Assistant's bus
EVENT_TRACK_STARTED = "hearth_track_started"
EVENT_TRACK_ENDED = "hearth_track_ended"
EVENT_DRAFT_ADDED = "hearth_draft_added"
EVENT_RIP_FINISHED = "hearth_rip_finished"

# Services
SERVICE_PLAY_SEARCH = "play_search"
SERVICE_SET_PARTY_MODE = "set_party_mode"
SERVICE_SNAPSHOT = "snapshot"
SERVICE_RESTORE = "restore"

# Media ids
URI_SCHEME = "hearth://"
