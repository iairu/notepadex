# NotepadEX's terminal: marks each prompt, command and result (OSC 133) and
# says which folder the shell is in. fish 4 marks them itself.
if status is-interactive; and not set -q __nex_loaded
    set -g __nex_loaded 1

    function __nex_cwd --on-event fish_prompt
        printf '\e]633;P;Cwd=%s\a' (string replace -a '\\' '\\\\' -- "$PWD" | string join '')
    end

    if test (string split . -- $version)[1] -lt 4
        functions -q fish_prompt; or function fish_prompt
            echo -n '> '
        end
        functions -c fish_prompt __nex_fish_prompt
        function fish_prompt
            set -l last $status
            printf '\e]133;A\a'
            # the prompt sees the command's own status
            __nex_status $last
            __nex_fish_prompt
            printf '\e]133;B\a'
        end
        function __nex_status
            return $argv[1]
        end
        function __nex_preexec --on-event fish_preexec
            printf '\e]133;C;cmdline_url=%s\a' (string escape --style=url -- "$argv[1]" | string join '%0A')
        end
        function __nex_postexec --on-event fish_postexec
            printf '\e]133;D;%s\a' $status
        end
    end
end
