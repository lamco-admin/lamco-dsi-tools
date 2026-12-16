# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_dsisee_global_optspecs
    string join \n v/verbose json timeout= junit= machine-every= out= h/help V/version
end

function __fish_dsisee_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_dsisee_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_dsisee_using_subcommand
    set -l cmd (__fish_dsisee_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c dsisee -n "__fish_dsisee_needs_command" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_needs_command" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_needs_command" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_needs_command" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_needs_command" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_needs_command" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_needs_command" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_needs_command" -s V -l version -d 'Print version'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "portal" -d 'XDG Desktop Portal: interfaces, backends, properties, name ownership'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "pipewire" -d 'PipeWire: object graph and driver timing'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "wayland" -d 'Compositor identity and Wayland protocol list'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "session" -d 'Login session state from systemd-logind'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "eis" -d 'libei input, read-only: what is installed, connection probe, event records'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "input" -d 'Input routes: What is advertised, a witness window, the InputCapture portal'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "capture" -d 'Screen capture, by Wayland protocol or the ScreenCast portal: Timing and records'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "clipboard" -d 'The clipboard: Which routes a desktop offers, and the selections seen'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "output" -d 'Outputs: Each screen as each interface describes it'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "audio" -d 'Audio: The audio part of the PipeWire graph, and a stream on a sink\'s monitor'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "observe" -d 'Run every dissector that may run and emit one capture'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "check" -d 'Run observe, then print the health summary of that capture'
complete -c dsisee -n "__fish_dsisee_needs_command" -f -a "help" -d 'Show command help: all commands, one group, or one command'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -f -a "diagnose" -d 'Record the portal\'s interfaces, backends and properties'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and not __fish_seen_subcommand_from diagnose probe" -f -a "probe" -d 'Record the portal, then watch its bus names change owner'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -l wake-portal -d 'If the portal is not running, ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -l wake-services -d 'If a service this command reads is started on demand and is not running (the portal, a desktop\'s display configuration service), ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from diagnose" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -s d -l duration -d 'How long to watch bus names change owner (seconds)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l soak -d 'Record for this long (as 90s, 30m or 2h) in the place of --duration, and write the capture to --out as a stream while the run goes' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l soak-cap -d 'With --soak: End the run when its file reaches this size (as 500M or 4G; 0 for no cap)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l soak-progress -d 'With --soak: Say on standard error how far the run is, this often (0 for never)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l wake-portal -d 'If the portal is not running, ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l wake-services -d 'If a service this command reads is started on demand and is not running (the portal, a desktop\'s display configuration service), ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand portal; and __fish_seen_subcommand_from probe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -f -a "diagnose" -d 'Record the PipeWire object graph from pw-dump'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and not __fish_seen_subcommand_from diagnose probe" -f -a "probe" -d 'Record pw-profiler output and summarize driver cycle timing'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from diagnose" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from diagnose" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from diagnose" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from diagnose" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from diagnose" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from diagnose" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from diagnose" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from probe" -s d -l duration -d 'How long to collect profiler output (seconds)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from probe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from probe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from probe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from probe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from probe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from probe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand pipewire; and __fish_seen_subcommand_from probe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -f -a "diagnose" -d 'Record the compositor\'s process and version, with each fact\'s source'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and not __fish_seen_subcommand_from diagnose protocols" -f -a "protocols" -d 'Record the Wayland globals, then sort them by a built-in table'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from diagnose" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from diagnose" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from diagnose" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from diagnose" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from diagnose" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from diagnose" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from diagnose" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from protocols" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from protocols" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from protocols" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from protocols" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from protocols" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from protocols" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand wayland; and __fish_seen_subcommand_from protocols" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -f -a "logind" -d 'Record each login session\'s state as a snapshot'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and not __fish_seen_subcommand_from logind remote-desktop" -f -a "remote-desktop" -d 'Read the draft interface for remote desktop servers from the session bus'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from logind" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from logind" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from logind" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from logind" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from logind" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from logind" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from logind" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from remote-desktop" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from remote-desktop" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from remote-desktop" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from remote-desktop" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from remote-desktop" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from remote-desktop" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand session; and __fish_seen_subcommand_from remote-desktop" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -f -a "diagnose" -d 'Record what of libei is installed and which compositor is running'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -f -a "probe" -d 'Open a libei connection through the portal and report its life'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and not __fish_seen_subcommand_from diagnose probe observe" -f -a "observe" -d 'Record every libei event from a portal connection'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from diagnose" -s f -l format -d 'Output format' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from diagnose" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from diagnose" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from diagnose" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from diagnose" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from diagnose" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from diagnose" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from diagnose" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -s d -l duration -d 'Duration to keep the connection open after the handshake (seconds)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -s f -l format -d 'Output format' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -l persist -d 'Portal session: Ask the portal to keep the permission, which has it issue a restore token (needs --restore-token)' -r -f -a "none\t'Not at all: The session is opened the way a first-time caller opens it'
transient\t'For as long as the program that asked is running'
permanent\t'Until a person revokes it'"
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -l restore-token -d 'Portal session: The file a restore token is read from and sent when it holds one, and a token the portal issues is written to (mode 0600)' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from probe" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -s d -l duration -d 'Duration to observe the EIS stream (seconds)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -l persist -d 'Portal session: Ask the portal to keep the permission, which has it issue a restore token (needs --restore-token)' -r -f -a "none\t'Not at all: The session is opened the way a first-time caller opens it'
transient\t'For as long as the program that asked is running'
permanent\t'Until a person revokes it'"
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -l restore-token -d 'Portal session: The file a restore token is read from and sent when it holds one, and a token the portal issues is written to (mode 0600)' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand eis; and __fish_seen_subcommand_from observe" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -f -a "routes" -d 'Say which input routes this desktop advertises, in both directions'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -f -a "witness" -d 'Open a window and record the input events delivered to it'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and not __fish_seen_subcommand_from routes witness capture" -f -a "capture" -d 'Open an InputCapture portal session and record what the portal reports'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from routes" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from routes" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from routes" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from routes" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from routes" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from routes" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from routes" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -s d -l duration -d 'How long the window stays open and records, in seconds' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l max-events -d 'Stop after this many input events (default: 5000, and no limit with --soak)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -s o -l output -d 'Make the window fill this output, by the name `wl_output` gives it' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l wait-focus -d 'Wait this long at most (as 30s) for the window to be given the keyboard focus before --duration starts to count, and record when it came' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l soak -d 'Record for this long (as 90s, 30m or 2h) in the place of --duration, and write the capture to --out as a stream while the run goes' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l soak-cap -d 'With --soak: End the run when its file reaches this size (as 500M or 4G; 0 for no cap)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l soak-progress -d 'With --soak: Say on standard error how far the run is, this often (0 for never)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l fullscreen -d 'Ask the compositor to make the window fill an output'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l markers -d 'Answer each input event with a frame that carries a screen marker, for `dsitell glass`'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from witness" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -s d -l duration -d 'How long to keep the session and record its signals, in seconds' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -l capabilities -d 'The kinds of input to ask for, separated by commas' -r -f -a "keyboard\t''
pointer\t''
touchscreen\t''"
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand input; and __fish_seen_subcommand_from capture" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -f -a "probe" -d 'Capture frames and summarize their timing, with gaps'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and not __fish_seen_subcommand_from probe observe" -f -a "observe" -d 'Record every capture session and frame event'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -s d -l duration -d 'Duration to capture frames (seconds)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -s o -l output -d 'Name of the output to capture, as `wl_output` names it (default: the first output)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l route -d 'The capture route to use' -r -f -a "auto\t'The route that is there: A Wayland capture protocol the compositor advertises, or the portal with --allow-dialogs'
ext-image-copy\t'ext-image-copy-capture-v1'
wlr-screencopy\t'wlr-screencopy'
portal\t'The portal\'s screen cast and its stream, which shows a permission dialog'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l source-types -d 'Portal route: The kinds of source the dialog may offer, separated by commas; `virtual` asks the desktop for a virtual monitor' -r -f -a "monitor\t'A whole monitor'
window\t'One window'
virtual\t'A virtual monitor the compositor creates for the cast'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l cursor-mode -d 'Portal route: How the cursor appears in the stream' -r -f -a "hidden\t'Not in the stream at all'
embedded\t'Drawn into the frames'
metadata\t'Sent beside the frames, as metadata'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l session -d 'Portal route: The kind of session the streams are asked for on' -r -f -a "screen-cast\t'A screen cast session: Streams and nothing else'
remote-desktop\t'One remote desktop session with the keyboard and the pointer selected and the sources selected on it, as a remote desktop server opens'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l persist -d 'Portal session: Ask the portal to keep the permission, which has it issue a restore token (needs --restore-token)' -r -f -a "none\t'Not at all: The session is opened the way a first-time caller opens it'
transient\t'For as long as the program that asked is running'
permanent\t'Until a person revokes it'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l restore-token -d 'Portal session: The file a restore token is read from and sent when it holds one, and a token the portal issues is written to (mode 0600)' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l window -d 'ext-image-copy-capture: Capture a window in the place of an output, the one whose app id, title or identifier this is; with no value, the window of `dsido screen animate`' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l modifiers -d 'Portal route: The DRM format modifiers to offer with the DMA-BUF formats, which is auto (the implicit and the linear one), linear, all (every one the stream\'s node lists, read again once if it lists none, and said when it still lists none), or a list such as 0x100000000000009,0' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l pixel-formats -d 'Portal route: The pixel formats the stream accepts, by SPA\'s names and the one preferred first, as `RGBx,BGRx`. Each is offered as a DMA-BUF format and again as a memory format, in this order, and a producer that picks the consumer\'s first of the formats both name then picks the first of these (default: `BGRx,BGRA,RGBx,RGBA`, the order before there was a choice). Of the eight 8-bit RGB formats: `RGBx, BGRx, xRGB, xBGR, RGBA, BGRA, ARGB, ABGR`' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l hold-buffers -d 'Portal route: Keep the first this many buffers the stream gives, or `all` of them, and give none of them back until --hold-for has gone by from the first. A consumer that holds every buffer of its sender\'s pool, then lets them go, is what shows a sender that stops sending when none comes back. In this mode the instrument leaks one `PipeWire` stream object per run: The crate forbids unsafe code, and the library\'s buffer guard gives the buffer back when it is dropped, so a buffer can be kept past the event that dequeued it only by keeping the stream it borrows for good (nothing else is leaked, and the stream is disconnected at the end). Not with --soak' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l hold-for -d 'With --hold-buffers: How long the held buffers are kept, counted from the first (as 500ms, 2s or 1m; default: 2s). Give --duration and --frames room beyond it: The read lasts until the buffers are given back' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l buffers -d 'ext-image-copy-capture: The kind of buffer the instrument makes for the frames, shm or dmabuf. dmabuf allocates through libgbm on the render node the session names and needs the dmabuf build feature; wlr-screencopy and the portal route are not changed by it' -r -f -a "shm\t'A buffer of a `wl_shm` pool over a file of the instrument\'s own'
dmabuf\t'A DMA-BUF the instrument allocates through libgbm on the render node the session names, handed over through `zwp_linux_dmabuf_v1`'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l allow-dialogs -d 'Let --route auto take the portal route, which shows a permission dialog'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l cursor -d 'ext-image-copy-capture: Also capture the cursor\'s own session over the source, which gives where the cursor is, its hotspot, when it enters and leaves, and the frames of its image'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l read-markers -d 'Read each buffer\'s pixels and look for a screen marker; its counter, place and a confidence are stored, or figures of what its rows held, and no pixel'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l memory-buffers -d 'Portal route: Ask for memory buffers and no DMA-BUF, which are the buffers --read-markers can read'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l no-dmabuf-map -d 'With --read-markers: Map no DMA-BUF, neither in the instrument\'s helper on the portal route nor through libgbm with --buffers dmabuf. On the portal route a DMA-BUF is then read only where the stream\'s client library mapped it, and with --buffers dmabuf none is read'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from probe" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -s d -l duration -d 'Maximum duration to observe (seconds)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -s o -l output -d 'Name of the output to capture, as `wl_output` names it (default: the first output)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -s f -l frames -d 'Stop after this many frames (default: 5, and no limit with --soak)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l route -d 'The capture route to use' -r -f -a "auto\t'The route that is there: A Wayland capture protocol the compositor advertises, or the portal with --allow-dialogs'
ext-image-copy\t'ext-image-copy-capture-v1'
wlr-screencopy\t'wlr-screencopy'
portal\t'The portal\'s screen cast and its stream, which shows a permission dialog'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l source-types -d 'Portal route: The kinds of source the dialog may offer, separated by commas; `virtual` asks the desktop for a virtual monitor' -r -f -a "monitor\t'A whole monitor'
window\t'One window'
virtual\t'A virtual monitor the compositor creates for the cast'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l cursor-mode -d 'Portal route: How the cursor appears in the stream' -r -f -a "hidden\t'Not in the stream at all'
embedded\t'Drawn into the frames'
metadata\t'Sent beside the frames, as metadata'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l session -d 'Portal route: The kind of session the streams are asked for on' -r -f -a "screen-cast\t'A screen cast session: Streams and nothing else'
remote-desktop\t'One remote desktop session with the keyboard and the pointer selected and the sources selected on it, as a remote desktop server opens'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l persist -d 'Portal session: Ask the portal to keep the permission, which has it issue a restore token (needs --restore-token)' -r -f -a "none\t'Not at all: The session is opened the way a first-time caller opens it'
transient\t'For as long as the program that asked is running'
permanent\t'Until a person revokes it'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l restore-token -d 'Portal session: The file a restore token is read from and sent when it holds one, and a token the portal issues is written to (mode 0600)' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l window -d 'ext-image-copy-capture: Capture a window in the place of an output, the one whose app id, title or identifier this is; with no value, the window of `dsido screen animate`' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l modifiers -d 'Portal route: The DRM format modifiers to offer with the DMA-BUF formats, which is auto (the implicit and the linear one), linear, all (every one the stream\'s node lists, read again once if it lists none, and said when it still lists none), or a list such as 0x100000000000009,0' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l pixel-formats -d 'Portal route: The pixel formats the stream accepts, by SPA\'s names and the one preferred first, as `RGBx,BGRx`. Each is offered as a DMA-BUF format and again as a memory format, in this order, and a producer that picks the consumer\'s first of the formats both name then picks the first of these (default: `BGRx,BGRA,RGBx,RGBA`, the order before there was a choice). Of the eight 8-bit RGB formats: `RGBx, BGRx, xRGB, xBGR, RGBA, BGRA, ARGB, ABGR`' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l hold-buffers -d 'Portal route: Keep the first this many buffers the stream gives, or `all` of them, and give none of them back until --hold-for has gone by from the first. A consumer that holds every buffer of its sender\'s pool, then lets them go, is what shows a sender that stops sending when none comes back. In this mode the instrument leaks one `PipeWire` stream object per run: The crate forbids unsafe code, and the library\'s buffer guard gives the buffer back when it is dropped, so a buffer can be kept past the event that dequeued it only by keeping the stream it borrows for good (nothing else is leaked, and the stream is disconnected at the end). Not with --soak' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l hold-for -d 'With --hold-buffers: How long the held buffers are kept, counted from the first (as 500ms, 2s or 1m; default: 2s). Give --duration and --frames room beyond it: The read lasts until the buffers are given back' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l buffers -d 'ext-image-copy-capture: The kind of buffer the instrument makes for the frames, shm or dmabuf. dmabuf allocates through libgbm on the render node the session names and needs the dmabuf build feature; wlr-screencopy and the portal route are not changed by it' -r -f -a "shm\t'A buffer of a `wl_shm` pool over a file of the instrument\'s own'
dmabuf\t'A DMA-BUF the instrument allocates through libgbm on the render node the session names, handed over through `zwp_linux_dmabuf_v1`'"
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l soak -d 'Record for this long (as 90s, 30m or 2h) in the place of --duration, and write the capture to --out as a stream while the run goes' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l soak-cap -d 'With --soak: End the run when its file reaches this size (as 500M or 4G; 0 for no cap)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l soak-progress -d 'With --soak: Say on standard error how far the run is, this often (0 for never)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l quiet-reference -d 'Before the capture, hold still for this many seconds with nothing capturing, and read the compositor\'s processor time at both ends of the wait: The report then gives the compositor\'s milliseconds for each captured frame, beside what it spends unasked over the same time (a quiet reference window; not with --soak)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l until-file -d 'End the capture when a file appears at this path, which is how it is ended together with what it runs beside: `dsido screen animate ...; touch <path>`' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l allow-dialogs -d 'Let --route auto take the portal route, which shows a permission dialog'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l cursor -d 'ext-image-copy-capture: Also capture the cursor\'s own session over the source, which gives where the cursor is, its hotspot, when it enters and leaves, and the frames of its image'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l read-markers -d 'Read each buffer\'s pixels and look for a screen marker; its counter, place and a confidence are stored, or figures of what its rows held, and no pixel'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l memory-buffers -d 'Portal route: Ask for memory buffers and no DMA-BUF, which are the buffers --read-markers can read'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l no-dmabuf-map -d 'With --read-markers: Map no DMA-BUF, neither in the instrument\'s helper on the portal route nor through libgbm with --buffers dmabuf. On the portal route a DMA-BUF is then read only where the stream\'s client library mapped it, and with --buffers dmabuf none is read'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand capture; and __fish_seen_subcommand_from observe" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -f -a "routes" -d 'Say which routes to the clipboard this desktop offers'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and not __fish_seen_subcommand_from routes observe" -f -a "observe" -d 'Record the selections through one route, and read content on request'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from routes" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from routes" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from routes" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from routes" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from routes" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from routes" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from routes" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -s d -l duration -d 'How long to go on recording changes of the selections, in seconds (0 records the present state)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l mime -d 'A mime type to read a selection as; may be given more than once, in order of preference (default: the text types)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l max-bytes -d 'Stop a read at this many bytes' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l read-timeout -d 'Longest a source may take to deliver a selection\'s content, in seconds' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l keep-content -d 'Also store the first bytes of each content read in the capture (default: none; a clipboard can hold a password)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l route -d 'The clipboard route to use' -r -f -a "auto\t'The route that is there: A data-control protocol the compositor advertises, or the portal with --allow-dialogs'
ext-data-control\t'ext-data-control-v1'
wlr-data-control\t'wlr-data-control-unstable-v1'
portal\t'The portal\'s Clipboard interface, which shows a permission dialog'"
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l read -d 'Read the content of each selection that is seen, and record its length and SHA-256'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l allow-dialogs -d 'Let --route auto take the portal route, which shows a permission dialog'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand clipboard; and __fish_seen_subcommand_from observe" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and not __fish_seen_subcommand_from observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and not __fish_seen_subcommand_from observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and not __fish_seen_subcommand_from observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and not __fish_seen_subcommand_from observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and not __fish_seen_subcommand_from observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and not __fish_seen_subcommand_from observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and not __fish_seen_subcommand_from observe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and not __fish_seen_subcommand_from observe" -f -a "observe" -d 'Record every output through each interface that describes it'
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -s d -l duration -d 'How long to go on recording `wl_output` and `xdg_output` events, in seconds (0 records the present state)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -s o -l output -d 'Describe only the output of this name, as each interface names it; every output is still recorded' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -l wake-services -d 'If a desktop\'s display configuration service is started on demand and is not running, ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand output; and __fish_seen_subcommand_from observe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -f -a "observe" -d 'Record the PipeWire graph and say what of it is audio'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and not __fish_seen_subcommand_from observe stream" -f -a "stream" -d 'Listen on a sink\'s monitor: Formats, buffers, timing, markers heard'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from observe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -s d -l duration -d 'How long to listen, in seconds' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -l node -d 'The sink to listen on, by node id or node name (default: The default sink)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -l expect -d 'How many markers to expect; hearing fewer is a failure' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -l latency -d 'The buffer size to ask the graph for, in frames (default: The graph\'s own)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand audio; and __fish_seen_subcommand_from stream" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l allow-dialogs -d 'Also run the dissectors that show a permission dialog'
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l wake-portal -d 'If the portal is not running, ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l wake-services -d 'If a service this command reads is started on demand and is not running (the portal, a desktop\'s display configuration service), ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand observe" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l allow-dialogs -d 'Also run the dissectors that show a permission dialog'
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l wake-portal -d 'If the portal is not running, ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l wake-services -d 'If a service this command reads is started on demand and is not running (the portal, a desktop\'s display configuration service), ask D-Bus to start it, and record that the instrument did'
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand check" -s h -l help -d 'Print help'
complete -c dsisee -n "__fish_dsisee_using_subcommand help" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand help" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand help" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsisee -n "__fish_dsisee_using_subcommand help" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsisee -n "__fish_dsisee_using_subcommand help" -s v -l verbose -d 'Enable verbose output'
complete -c dsisee -n "__fish_dsisee_using_subcommand help" -l json -d 'Output JSON instead of human-readable text'
complete -c dsisee -n "__fish_dsisee_using_subcommand help" -s h -l help -d 'Print help'
