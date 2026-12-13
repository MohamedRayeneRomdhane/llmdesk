# Prints every attribute the terminal must draw, for a visual check.
$e = [char]27
"$e[31mred $e[32mgreen $e[33myellow $e[34mblue $e[35mmagenta $e[36mcyan $e[0mplain"
"$e[1mbold$e[0m $e[2mdim$e[0m $e[3mitalic$e[0m $e[4munderline$e[0m $e[7minverse$e[0m $e[9mstrike$e[0m"
"$e[38;2;255;135;0mtruecolor orange$e[0m $e[48;5;24m 256 background $e[0m"
$ramp = ''; foreach ($i in 0..60) { $ramp += "$e[48;2;$($i*4);80;$(250-$i*4)m " }; "$ramp$e[0m"
-join ([char[]](0x250c,0x2500,0x2500,0x252c,0x2500,0x2500,0x2510))
-join ([char[]](0x2502,0x2588,0x2593,0x2502,0x2592,0x2591,0x2502))
-join ([char[]](0x2514,0x2500,0x2500,0x2534,0x2500,0x2500,0x2518))
"symbols " + (-join ([char[]](0x23f5,0x23f5,0x20,0x23f8,0x20,0x273b,0x20,0x23bf,0x20,0x2714,0x20,0x2610,0x20,0x280b,0x20,0x25d0))) + "|aligned"
"wide    " + (-join ([char[]](0x65e5,0x672c,0x8a9e))) + "|aligned"
