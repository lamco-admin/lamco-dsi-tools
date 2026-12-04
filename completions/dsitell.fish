# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_dsitell_global_optspecs
    string join \n json h/help V/version
end

function __fish_dsitell_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_dsitell_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_dsitell_using_subcommand
    set -l cmd (__fish_dsitell_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c dsitell -n "__fish_dsitell_needs_command" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_needs_command" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_needs_command" -s V -l version -d 'Print version'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "health" -d 'The health summary of a capture, by function, with findings'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "timing" -d 'Every duration a capture supports, in one form'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "loop" -d 'Pair an injection capture with a witness capture: The closed loop'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "glass" -d 'Pair marked frames with the captured buffers that show them: Input to pixels'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "clipboard" -d 'Pair a clipboard set capture with a watcher\'s: The clipboard loop'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "audio" -d 'Pair an audio play capture with a monitor stream\'s: The audio loop'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "compare" -d 'Compare two captures: A baseline and a candidate'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "matrix" -d 'Set several captures side by side, one column each'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "replay" -d 'Read a capture again with this build\'s lenses'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "bundle" -d 'Write a redacted copy of a capture, with its health summary'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "scrub" -d 'Write a redacted copy of a directory of captures, with a manifest'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "findings" -d 'List the catalog of findings, or explain one'
complete -c dsitell -n "__fish_dsitell_needs_command" -f -a "help" -d 'Show command help: all commands or one command'
complete -c dsitell -n "__fish_dsitell_using_subcommand health" -l junit -d 'Write a JUnit XML report with one test case per function' -r -F
complete -c dsitell -n "__fish_dsitell_using_subcommand health" -l animation -d 'The capture of the `dsido screen animate` that ran beside these captures: The findings of the run then count only the lengths inside the time it was presenting' -r -F
complete -c dsitell -n "__fish_dsitell_using_subcommand health" -l fail-on-absent -d 'Also exit 1, and fail the JUnit case, for a function that is absent'
complete -c dsitell -n "__fish_dsitell_using_subcommand health" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand health" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l series -d 'Follow one figure over time: Its distribution over the whole capture, the lengths over each threshold, the longest ones with when they happened, and a row for each bucket of time. Takes one capture' -r
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l bucket -d 'With --series: The length of a bucket (as 10s, 1m or 500ms)' -r
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l over -d 'With --series: Count the lengths longer than this (as 50ms); may be given several times. Without it the threshold is ten times the median' -r
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l from -d 'With --series: Count only the lengths that began this long after the start of the capture or later (as 5s or 2m)' -r
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l until -d 'With --series: Count only the lengths that ended this long after the start of the capture or earlier (as 570s or 9m)' -r
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l animation -d 'With --series: The capture of the `dsido screen animate` that ran beside this capture; only the lengths inside the time it was presenting are counted' -r -F
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l markdown -d 'With --series: Print the report as Markdown'
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l exclude-locked -d 'With --series: Leave out the lengths that reached into a time in which the capture\'s own watch says the session was locked, idle, not active or had an output switched off'
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand timing" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand loop" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand loop" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand glass" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand glass" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand clipboard" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand clipboard" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand audio" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand audio" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand compare" -l fail-on -d 'Exit 1 on a regression of these classes: findings, health, coverage, interfaces, timing, all' -r -f -a "findings\t''
health\t''
coverage\t''
interfaces\t''
timing\t''
all\t''"
complete -c dsitell -n "__fish_dsitell_using_subcommand compare" -l timing-threshold -d 'How many percent longer a median has to be to count as a timing regression' -r
complete -c dsitell -n "__fish_dsitell_using_subcommand compare" -l timing-min-count -d 'How many values both medians have to rest on to count as a timing regression' -r
complete -c dsitell -n "__fish_dsitell_using_subcommand compare" -l junit -d 'Write a JUnit XML report with one test case per class of regression' -r -F
complete -c dsitell -n "__fish_dsitell_using_subcommand compare" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand compare" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand matrix" -l markdown -d 'Print Markdown tables in place of text'
complete -c dsitell -n "__fish_dsitell_using_subcommand matrix" -l all-timings -d 'Also list the figures about the instrument\'s own run'
complete -c dsitell -n "__fish_dsitell_using_subcommand matrix" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand matrix" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand replay" -l out -d 'Write the capture with this build\'s reading beside its records (one capture only)' -r -F
complete -c dsitell -n "__fish_dsitell_using_subcommand replay" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand replay" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand bundle" -l out -d 'The file the bundle is written to' -r -F
complete -c dsitell -n "__fish_dsitell_using_subcommand bundle" -l redact-app-ids -d 'Also replace the application identifiers of the windows a capture taken with --window lists'
complete -c dsitell -n "__fish_dsitell_using_subcommand bundle" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand bundle" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand scrub" -l out -d 'The directory the redacted copies and the manifest are written to' -r -F
complete -c dsitell -n "__fish_dsitell_using_subcommand scrub" -l redact-app-ids -d 'Also replace the application identifiers of the windows a capture taken with --window lists'
complete -c dsitell -n "__fish_dsitell_using_subcommand scrub" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand scrub" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand findings" -l markdown -d 'Print the catalog as the reference document'
complete -c dsitell -n "__fish_dsitell_using_subcommand findings" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand findings" -s h -l help -d 'Print help'
complete -c dsitell -n "__fish_dsitell_using_subcommand help" -l json -d 'Output JSON instead of human-readable text'
complete -c dsitell -n "__fish_dsitell_using_subcommand help" -s h -l help -d 'Print help'
