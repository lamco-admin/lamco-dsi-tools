# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_dsido_global_optspecs
    string join \n v/verbose json timeout= junit= machine-every= out= h/help V/version
end

function __fish_dsido_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_dsido_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_dsido_using_subcommand
    set -l cmd (__fish_dsido_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c dsido -n "__fish_dsido_needs_command" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_needs_command" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_needs_command" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_needs_command" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_needs_command" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_needs_command" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_needs_command" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_needs_command" -s V -l version -d 'Print version'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "eis" -d 'Input through libei and the RemoteDesktop portal'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "wlr" -d 'Input through the wlroots virtual keyboard and pointer'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "kernel" -d 'Input through a kernel uinput device, by way of the dsido-uinput helper'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "input-capture" -d 'The InputCapture portal, enabled: Barriers that take the pointer'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "clipboard" -d 'The clipboard: Put marked content on it and record who asks for it'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "output" -d 'Outputs: Change a mode, scale or transform, and put it back'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "screen" -d 'The screen: Present marked frames at a rate, for capture to have change to see'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "audio" -d 'Audio: Play a marked sound into a sink, to time it to its monitor'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "load" -d 'Load: Keep processors busy or hold memory, recorded, to measure under'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "session" -d 'The session: Hold an idle inhibitor, so a long run is not locked away'
complete -c dsido -n "__fish_dsido_needs_command" -f -a "help" -d 'Show command help: all commands, one group, or one command'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -f -a "inject" -d 'Inject a key, text, a click, a pointer motion or a scroll'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and not __fish_seen_subcommand_from inject replay" -f -a "replay" -d 'Send the action an injection capture recorded again'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l at -d 'click, move, touch: An absolute position, as x,y inside --extent. touch drag: Where the finger goes down' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l to -d 'touch drag: Where the finger comes up, as x,y inside --extent' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l steps -d 'touch drag: How many motions the way from --at to --to is sent as (default: 10)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l step-ms -d 'touch drag: How long after each motion the next is sent, in milliseconds (default: 10)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l by -d 'move: A relative motion, as dx,dy. scroll: Wheel notches, as dx,dy (positive is right and down)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l button -d 'click: The button' -r -f -a "left\t''
right\t''
middle\t''"
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l extent -d 'The area absolute positions are in, as width,height' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l wait-witness -d 'Send nothing until a `dsisee input witness` window says it has the keyboard focus, for this long at most (as 20s), and nothing at all when none has it by then' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l settle-ms -d 'For a touch, unless --wait-witness is given: How long the touchscreen device is given after it starts emulating before the first touch step, in milliseconds (at most 5000)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l persist -d 'Portal session: Ask the portal to keep the permission, which has it issue a restore token (needs --restore-token)' -r -f -a "none\t'Not at all: The session is opened the way a first-time caller opens it'
transient\t'For as long as the program that asked is running'
permanent\t'Until a person revokes it'"
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l restore-token -d 'Portal session: The file a restore token is read from and sent when it holds one, and a token the portal issues is written to (mode 0600)' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from inject" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l settle-ms -d 'For a touch, unless --wait-witness is given: How long the touchscreen device is given after it starts emulating before the first touch step, in milliseconds (at most 5000)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l persist -d 'Portal session: Ask the portal to keep the permission, which has it issue a restore token (needs --restore-token)' -r -f -a "none\t'Not at all: The session is opened the way a first-time caller opens it'
transient\t'For as long as the program that asked is running'
permanent\t'Until a person revokes it'"
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l restore-token -d 'Portal session: The file a restore token is read from and sent when it holds one, and a token the portal issues is written to (mode 0600)' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand eis; and __fish_seen_subcommand_from replay" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -f -a "inject" -d 'Inject a key, text, a click, a pointer motion or a scroll'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and not __fish_seen_subcommand_from inject replay" -f -a "replay" -d 'Send the action an injection capture recorded again'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l at -d 'click, move, touch: An absolute position, as x,y inside --extent. touch drag: Where the finger goes down' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l to -d 'touch drag: Where the finger comes up, as x,y inside --extent' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l steps -d 'touch drag: How many motions the way from --at to --to is sent as (default: 10)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l step-ms -d 'touch drag: How long after each motion the next is sent, in milliseconds (default: 10)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l by -d 'move: A relative motion, as dx,dy. scroll: Wheel notches, as dx,dy (positive is right and down)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l button -d 'click: The button' -r -f -a "left\t''
right\t''
middle\t''"
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l extent -d 'The area absolute positions are in, as width,height' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l wait-witness -d 'Send nothing until a `dsisee input witness` window says it has the keyboard focus, for this long at most (as 20s), and nothing at all when none has it by then' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l layout -d 'The keyboard layout to upload and to type a text on, as an XKB layout or layout,variant (us, gb, de, fr; default: us)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from inject" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from replay" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from replay" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from replay" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from replay" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from replay" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from replay" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand wlr; and __fish_seen_subcommand_from replay" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -f -a "inject" -d 'Inject a key, text, a click, a pointer motion or a scroll'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and not __fish_seen_subcommand_from inject replay" -f -a "replay" -d 'Send the action an injection capture recorded again'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l at -d 'click, move, touch: An absolute position, as x,y inside --extent. touch drag: Where the finger goes down' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l to -d 'touch drag: Where the finger comes up, as x,y inside --extent' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l steps -d 'touch drag: How many motions the way from --at to --to is sent as (default: 10)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l step-ms -d 'touch drag: How long after each motion the next is sent, in milliseconds (default: 10)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l by -d 'move: A relative motion, as dx,dy. scroll: Wheel notches, as dx,dy (positive is right and down)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l button -d 'click: The button' -r -f -a "left\t''
right\t''
middle\t''"
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l extent -d 'The area absolute positions are in, as width,height' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l wait-witness -d 'Send nothing until a `dsisee input witness` window says it has the keyboard focus, for this long at most (as 20s), and nothing at all when none has it by then' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l helper -d 'The helper program (default: dsido-uinput in the directory dsido is in)' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l elevate-with -d 'A program to start the helper with, which is how the helper gets rights the user lacks (for example sudo)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l settle-ms -d 'How long the new device is given before the first step, in milliseconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l settle-after-ms -d 'How long the device is kept after the last step before it is removed, in milliseconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from inject" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l helper -d 'The helper program (default: dsido-uinput in the directory dsido is in)' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l elevate-with -d 'A program to start the helper with, which is how the helper gets rights the user lacks (for example sudo)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l settle-ms -d 'How long the new device is given before the first step, in milliseconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l settle-after-ms -d 'How long the device is kept after the last step before it is removed, in milliseconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand kernel; and __fish_seen_subcommand_from replay" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and not __fish_seen_subcommand_from enable" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and not __fish_seen_subcommand_from enable" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and not __fish_seen_subcommand_from enable" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and not __fish_seen_subcommand_from enable" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and not __fish_seen_subcommand_from enable" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and not __fish_seen_subcommand_from enable" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and not __fish_seen_subcommand_from enable" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and not __fish_seen_subcommand_from enable" -f -a "enable" -d 'Open an InputCapture session, enable it, and record each activation'
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -s d -l duration -d 'How long to keep the session and record its signals, in seconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -l capabilities -d 'The kinds of input to ask for, separated by commas' -r -f -a "keyboard\t''
pointer\t''
touchscreen\t''"
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand input-capture; and __fish_seen_subcommand_from enable" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and not __fish_seen_subcommand_from set" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and not __fish_seen_subcommand_from set" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and not __fish_seen_subcommand_from set" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and not __fish_seen_subcommand_from set" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and not __fish_seen_subcommand_from set" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and not __fish_seen_subcommand_from set" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and not __fish_seen_subcommand_from set" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and not __fish_seen_subcommand_from set" -f -a "set" -d 'Make marked content the selection, hold it, and record each read of it'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l size -d 'Make the content this many bytes long, by repeating it' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l mime -d 'A mime type to offer the content as; may be given more than once (default: the text types)' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l hold -d 'How long to hold the selection, in seconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l keep-content -d 'Also store the first bytes of the content in the capture (default: none)' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l route -d 'The clipboard route to use' -r -f -a "auto\t'The route that is there: A data-control protocol the compositor advertises, or the portal with --allow-dialogs'
ext-data-control\t'ext-data-control-v1'
wlr-data-control\t'wlr-data-control-unstable-v1'
portal\t'The portal\'s Clipboard interface, which shows a permission dialog'"
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l dialog-timeout -d 'Longest wait for the permission dialog to be answered, in seconds (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l primary -d 'Set the primary selection, which a middle click pastes, and not the clipboard'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l allow-dialogs -d 'Let --route auto take the portal route, which shows a permission dialog'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand clipboard; and __fish_seen_subcommand_from set" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsido -n "__fish_dsido_using_subcommand output; and not __fish_seen_subcommand_from set" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and not __fish_seen_subcommand_from set" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and not __fish_seen_subcommand_from set" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and not __fish_seen_subcommand_from set" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand output; and not __fish_seen_subcommand_from set" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand output; and not __fish_seen_subcommand_from set" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand output; and not __fish_seen_subcommand_from set" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand output; and not __fish_seen_subcommand_from set" -f -a "set" -d 'Test a change of an output, apply it, hold it, and restore the state'
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -s o -l output -d 'The output to change, by the name its head, monitor or device has (default: the first enabled output)' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l mode -d 'The mode to set, as `WIDTHxHEIGHT` or `WIDTHxHEIGHT@HZ`; it has to be one the output offers' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l scale -d 'The scale to set' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l transform -d 'The transform to set: normal, 90, 180, 270, flipped, `flipped_90`, `flipped_180` or `flipped_270`' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l hold -d 'How long to hold the change before the prior state is applied again, in seconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l route -d 'The interface to change the output through' -r -f -a "auto\t'The interface this session has: wlr-output-management, `KWin`\'s output management, or Mutter\'s `DisplayConfig`'
wlr\t'wlr-output-management, of wlroots compositors'
mutter\t'`org.gnome.Mutter.DisplayConfig` on the session bus, of GNOME'
kde\t'`kde_output_management_v2`, of `KWin`'"
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l test-only -d 'Ask the desktop whether it would take the change, and apply nothing'
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l persistent -d 'GNOME route: Apply and restore with Mutter\'s method `persistent`, which writes the user\'s monitor configuration, in the place of `temporary`'
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand output; and __fish_seen_subcommand_from set" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and not __fish_seen_subcommand_from animate" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and not __fish_seen_subcommand_from animate" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and not __fish_seen_subcommand_from animate" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and not __fish_seen_subcommand_from animate" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand screen; and not __fish_seen_subcommand_from animate" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and not __fish_seen_subcommand_from animate" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and not __fish_seen_subcommand_from animate" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and not __fish_seen_subcommand_from animate" -f -a "animate" -d 'Open a window that presents a marked frame at a requested rate'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -s d -l duration -d 'How long the window stays open and presents, in seconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l rate -d 'Frames to present in a second, 1 to 240' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l pattern -d 'What changes from one frame to the next beside the marker' -r -f -a "marker\t'Only the marker changes, so a commit damages 216 by 216 pixels'
flash\t'The whole window changes between two dark shades, so a commit damages all of it'"
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -s o -l output -d 'Make the window fill this output, by the name `wl_output` gives it' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l soak -d 'Record for this long (as 90s, 30m or 2h) in the place of --duration, and write the capture to --out as a stream while the run goes' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l soak-cap -d 'With --soak: End the run when its file reaches this size (as 500M or 4G; 0 for no cap)' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l soak-progress -d 'With --soak: Say on standard error how far the run is, this often (0 for never)' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l fullscreen -d 'Ask the compositor to make the window fill an output'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l inhibit-idle -d 'Hold the idle inhibitors of logind and the session while the window presents, so a long run is not locked away'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand screen; and __fish_seen_subcommand_from animate" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsido -n "__fish_dsido_using_subcommand audio; and not __fish_seen_subcommand_from play" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and not __fish_seen_subcommand_from play" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and not __fish_seen_subcommand_from play" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and not __fish_seen_subcommand_from play" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand audio; and not __fish_seen_subcommand_from play" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand audio; and not __fish_seen_subcommand_from play" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand audio; and not __fish_seen_subcommand_from play" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand audio; and not __fish_seen_subcommand_from play" -f -a "play" -d 'Play a short marked sound into a sink and record each buffer written'
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l node -d 'The sink to play into, by node id or node name (default: The default sink)' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l level -d 'The marker\'s level, in dB relative to full scale (0 is full scale)' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l repeat -d 'How many markers to play' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l interval-ms -d 'From the start of one marker to the start of the next, in milliseconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l lead-ms -d 'Silence before the first marker, in milliseconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l tail-ms -d 'Silence after the last marker, in milliseconds' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l latency -d 'The buffer size to ask the graph for, in frames (default: The graph\'s own)' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand audio; and __fish_seen_subcommand_from play" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -f -a "cpu" -d 'Keep a number of threads busy for a time, and record what they got done'
complete -c dsido -n "__fish_dsido_using_subcommand load; and not __fish_seen_subcommand_from cpu memory" -f -a "memory" -d 'Allocate memory, write to all of it, and hold it for a time'
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -l workers -d 'How many threads to keep busy' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -s d -l duration -d 'How long the load lasts (as 30s, 5m or 1h)' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from cpu" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -l mb -d 'How much memory to allocate and write to, in megabytes of 1024 by 1024 bytes' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -s d -l duration -d 'How long the memory is held (as 30s, 5m or 1h)' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand load; and __fish_seen_subcommand_from memory" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand session; and not __fish_seen_subcommand_from inhibit" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand session; and not __fish_seen_subcommand_from inhibit" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand session; and not __fish_seen_subcommand_from inhibit" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand session; and not __fish_seen_subcommand_from inhibit" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand session; and not __fish_seen_subcommand_from inhibit" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand session; and not __fish_seen_subcommand_from inhibit" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand session; and not __fish_seen_subcommand_from inhibit" -s h -l help -d 'Print help'
complete -c dsido -n "__fish_dsido_using_subcommand session; and not __fish_seen_subcommand_from inhibit" -f -a "inhibit" -d 'Take the idle inhibitors of logind and the session, hold them, and record each step'
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -l what -d 'What to hold off' -r -f -a "idle\t'The session being treated as idle: Its lock, its blanking'"
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -s d -l duration -d 'How long the inhibitor is held (as 90s, 30m or 2h)' -r
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand session; and __fish_seen_subcommand_from inhibit" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c dsido -n "__fish_dsido_using_subcommand help" -l timeout -d 'Limit on the command\'s working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)' -r
complete -c dsido -n "__fish_dsido_using_subcommand help" -l junit -d 'Write a JUnit XML test report after execution' -r
complete -c dsido -n "__fish_dsido_using_subcommand help" -l machine-every -d 'Beside the readings at the start and at the end, read the machine\'s state this often while a command records for a window (as 1s or 500ms; 100ms at least)' -r
complete -c dsido -n "__fish_dsido_using_subcommand help" -l out -d 'Also write the command\'s capture, as JSON, to this file' -r -F
complete -c dsido -n "__fish_dsido_using_subcommand help" -s v -l verbose -d 'Enable verbose output'
complete -c dsido -n "__fish_dsido_using_subcommand help" -l json -d 'Output JSON instead of human-readable text'
complete -c dsido -n "__fish_dsido_using_subcommand help" -s h -l help -d 'Print help'
