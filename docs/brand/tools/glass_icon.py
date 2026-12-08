# Writes the glass app icon SVGs (iOS / maskable) from one template.
import sys
SHEET = "M0 0H24L32 8V32H0Z"
LETTERS = "M5 6H13.5V9.6H5Z M5 14.2H11V17.8H5Z M5 22.4H13.5V26H5Z M15.5 6L19.388 6L21.25 10.892L23.112 6L27 6L23.194 16L27 26L23.112 26L21.25 21.108L19.388 26L15.5 26L19.306 16Z"
def icon(scale):
    # scale: share of the tile the sheet takes
    s = 1024 * scale / 32
    off = (1024 - 32 * s) / 2
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024" role="img" aria-label="NotepadEX">
<title>NotepadEX</title>
<defs>
  <linearGradient id="ground" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#1D1D2A"/><stop offset=".55" stop-color="#0D0D12"/><stop offset="1" stop-color="#07070A"/>
  </linearGradient>
  <radialGradient id="bounce" cx=".5" cy=".62" r=".5">
    <stop offset="0" stop-color="#FCEE0A" stop-opacity=".20"/><stop offset=".6" stop-color="#FCEE0A" stop-opacity=".05"/><stop offset="1" stop-color="#FCEE0A" stop-opacity="0"/>
  </radialGradient>
  <linearGradient id="sheen" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#fff" stop-opacity=".10"/><stop offset=".45" stop-color="#fff" stop-opacity="0"/>
  </linearGradient>
  <linearGradient id="sheet" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#FFF766"/><stop offset=".18" stop-color="#FCEE0A"/><stop offset=".8" stop-color="#FCEE0A"/><stop offset="1" stop-color="#E6D600"/>
  </linearGradient>
  <linearGradient id="rimTop" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#fff" stop-opacity=".95"/><stop offset=".12" stop-color="#fff" stop-opacity="0"/>
    <stop offset=".9" stop-color="#fff" stop-opacity="0"/><stop offset="1" stop-color="#fff" stop-opacity=".55"/>
  </linearGradient>
  <linearGradient id="ink" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#23232F"/><stop offset=".25" stop-color="#0D0D12"/><stop offset="1" stop-color="#0D0D12"/>
  </linearGradient>
  <linearGradient id="inkRim" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#fff" stop-opacity=".5"/><stop offset=".2" stop-color="#fff" stop-opacity="0"/>
    <stop offset=".85" stop-color="#fff" stop-opacity="0"/><stop offset="1" stop-color="#fff" stop-opacity=".22"/>
  </linearGradient>
  <filter id="lift" x="-30%" y="-30%" width="160%" height="170%">
    <feGaussianBlur in="SourceAlpha" stdDeviation=".9"/><feOffset dy="1.1"/>
    <feComponentTransfer><feFuncA type="linear" slope=".7"/></feComponentTransfer>
    <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>
  </filter>
  <filter id="press" x="-20%" y="-20%" width="140%" height="150%">
    <feGaussianBlur in="SourceAlpha" stdDeviation=".28"/><feOffset dy=".38"/>
    <feComponentTransfer><feFuncA type="linear" slope=".55"/></feComponentTransfer>
    <feFlood flood-color="#5C5200"/><feComposite operator="in" in2="SourceAlpha"/>
  </filter>
  <clipPath id="inSheet"><path d="{SHEET}"/></clipPath>
  <clipPath id="inInk"><path d="{LETTERS}"/></clipPath>
</defs>
<!-- layer 1: the Void tile, dark glass lit from above -->
<rect width="1024" height="1024" fill="url(#ground)"/>
<rect width="1024" height="1024" fill="url(#bounce)"/>
<rect width="1024" height="1024" fill="url(#sheen)"/>
<g transform="translate({off:.2f} {off:.2f}) scale({s:.4f})">
  <!-- layer 2: the sheet, a slab of yellow glass -->
  <g filter="url(#lift)"><path d="{SHEET}" fill="url(#sheet)"/></g>
  <g clip-path="url(#inSheet)">
    <path d="{SHEET}" fill="none" stroke="#3A3400" stroke-opacity=".35" stroke-width=".22"/>
    <path d="{SHEET}" fill="none" stroke="url(#rimTop)" stroke-width=".7"/>
  </g>
  <!-- layer 3: the letters, ink glass resting on the sheet -->
  <path d="{LETTERS}" filter="url(#press)" opacity=".8"/>
  <path d="{LETTERS}" fill="url(#ink)"/>
  <g clip-path="url(#inInk)"><path d="{LETTERS}" fill="none" stroke="url(#inkRim)" stroke-width=".36"/></g>
</g>
</svg>
'''
open(sys.argv[1] + '/app-icon-glass.svg', 'w').write(icon(0.60))
open(sys.argv[1] + '/app-icon-glass-maskable.svg', 'w').write(icon(0.50))
