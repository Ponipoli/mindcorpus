import { useEffect, useMemo, useRef } from 'react'
import * as THREE from 'three'
import { OrbitControls } from 'three/addons/controls/OrbitControls.js'
import { source } from '../lib/format'

export interface GraphData {
  records: [number, string, string, string, number | null, number | null, number, number][] // id,title,kind,source,date,project,words,passages
  projects: [number, string, string][]
  topics: [number, string, number][]
  topicEdges: [number, number][]
  links: [number, number, number][]
}

export type Palette = 'forest' | 'aurora' | 'ocean' | 'lava' | 'sunset' | 'mono'
export const PALETTES: Record<Palette, string[]> = {
  forest: ['#6dff8e', '#3ddc6e', '#b6f36a', '#8cffc1', '#2fbf5b', '#d8ff9e', '#55e0a0', '#9be15d'],
  aurora: ['#45f0b0', '#38c8ff', '#a98bff', '#ff6fb5', '#ffd25a', '#7df07a', '#5a8cff', '#ff9a5a'],
  ocean: ['#5ad1ff', '#3d8bff', '#7ff0ff', '#2fd5c5', '#a6c8ff', '#4f6dff', '#9af5e0', '#62b0ff'],
  lava: ['#ff5a2e', '#ff9a1f', '#ffd23a', '#ff3b5c', '#ff7a45', '#ffb36b', '#e8452c', '#ffe08a'],
  sunset: ['#ff7a59', '#ffb347', '#ff5e99', '#c08bff', '#ffe28a', '#ff8fb1', '#ffa07a', '#9d8bff'],
  mono: ['#ffffff', '#d4d4d4', '#a8a8a8', '#eeeeee', '#bcbcbc', '#909090'],
}

export interface BrainOptions {
  layout: 'brain' | 'timeline'
  groupBy: 'project' | 'topic' | 'source' | 'month'
  colorBy: 'group' | 'source' | 'age'
  palette: Palette
  /** 0 = anatomy (brain + spine), 1 = layout (one sphere per group / timeline) */
  form: number
  newestTop: boolean
  showLinks: boolean
  showLabels: boolean
  turning: boolean
  speed: number
  pointSize: number
  linkOpacity: number
  lowPower: boolean
  /** soft coloured glow behind each of the larger groups */
  glow: boolean
}

export interface Group {
  key: string
  label: string
  count: number
  color: string
  kind: 'project' | 'topic' | 'source' | 'month' | 'stem'
  id?: number
}

interface Props {
  data: GraphData
  opts: BrainOptions
  highlight: Set<number> | null
  focusGroup: string | null
  onHover: (r: { id: number; title: string; source: string; date: number | null; group: string; passages: number; x: number; y: number } | null) => void
  onClick: (id: number) => void
  onGroups: (g: Group[]) => void
  onRenderer?: (info: string) => void
}

// ---------- deterministic randomness ----------
function rng(seed: number) {
  let s = (seed >>> 0) || 1
  return () => {
    s ^= s << 13
    s ^= s >>> 17
    s ^= s << 5
    return ((s >>> 0) % 1000003) / 1000003
  }
}
function gauss(r: () => number) {
  const u = Math.max(1e-6, r())
  return Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * r())
}

// ---------- anatomy ----------
const V = THREE.Vector3
const HEAD_C = new V(0, 2.85, 0.15)
const HEAD_R = new V(1.8, 1.38, 2.25)
const STEM_TOP = new V(0, 1.45, -0.42)

/** A point on the cortex for a unit direction: an ellipsoid with a longitudinal fissure,
 *  a flattened underside, temporal lobes and shallow folds. */
function cortex(dir: THREE.Vector3, depth: number, out = new V()) {
  const d = dir
  let r = 1
  r *= 1 - 0.16 * Math.exp(-((d.x / 0.1) ** 2)) * Math.max(0, d.y + 0.2) // fissure on top
  r *= 1 + 0.035 * Math.sin(d.x * 17 + d.z * 11) * Math.sin(d.y * 13 - d.z * 7) // folds
  if (d.y < -0.25) r *= 1 - 0.32 * Math.min(1, (-0.25 - d.y) * 1.6) * (1 - Math.abs(d.x) * 0.6) // flat underside
  const lobe = d.y < 0.15 && Math.abs(d.x) > 0.55 && d.z > -0.2 ? 1.06 : 1 // temporal lobes
  out.set(d.x * HEAD_R.x * r * depth * lobe, d.y * HEAD_R.y * r * depth, d.z * HEAD_R.z * r * depth).add(HEAD_C)
  return out
}

function spineAt(u: number, out = new V()) {
  out.set(0.07 * Math.sin(u * 5.2), STEM_TOP.y - u * 6.6, STEM_TOP.z + 0.28 * Math.sin(u * 3.1 + 0.4) - 0.12 * u)
  return out
}
const spineRadius = (u: number) => 0.19 - 0.08 * u

/** Root k: a drooping curve from the base of the spine, splitting into sub-branches. */
function rootAt(k: number, nRoots: number, v: number, branch: number, out = new V()) {
  const base = spineAt(1)
  const a = (k / nRoots) * Math.PI * 2 + 0.3
  const L = 1.3 + ((k * 7919) % 10) / 10 * 1.1
  const ctrl = new V(Math.cos(a) * L * 0.25, -1.3, Math.sin(a) * L * 0.25).add(base)
  const end = new V(Math.cos(a) * L, -2.6 - ((k * 31) % 7) * 0.12, Math.sin(a) * L * 0.85).add(base)
  const t = v
  out.copy(base).multiplyScalar((1 - t) * (1 - t)).addScaledVector(ctrl, 2 * (1 - t) * t).addScaledVector(end, t * t)
  // sub-branches peel off after 40% of the length
  const peel = Math.max(0, t - 0.4) ** 1.4
  const ba = a + (branch - 0.5) * 1.6
  out.x += Math.cos(ba) * peel * 0.9
  out.z += Math.sin(ba) * peel * 0.9
  out.y -= peel * 0.25 * branch
  return out
}

interface Layout {
  posA: Float32Array // anatomy
  posB: Float32Array // spheres / timeline
  owner: Int32Array // point → record index
  isHead: Uint8Array // the record's own (bigger) point
  shade: Float32Array // per-point brightness jitter
  gOf: string[]
  groups: Map<string, Group & { idx: number[] }>
  groupList: Group[]
  anchorA: Map<string, THREE.Vector3>
  anchorB: Map<string, THREE.Vector3>
  headA: Float32Array // record head positions (anatomy) for links
  headB: Float32Array
  t: Float32Array // 0 newest … 1 oldest
  idIndex: Map<number, number>
}

function buildLayout(data: GraphData, opts: BrainOptions): Layout {
  const recs = data.records
  const n = recs.length
  const topicOf = new Map<number, number>()
  for (const [rid, tid] of data.topicEdges) if (!topicOf.has(rid)) topicOf.set(rid, tid)
  const topicName = new Map(data.topics.map((t) => [t[0], t[1]]))
  const projName = new Map(data.projects.map((p) => [p[0], p[1]]))

  const keyOf = (r: GraphData['records'][number]): [string, string, Group['kind'], number?] => {
    switch (opts.groupBy) {
      case 'source':
        return ['s:' + r[3], source(r[3]).label, 'source']
      case 'month': {
        if (!r[4]) return ['stem', 'Undated', 'stem']
        const d = new Date(r[4])
        return ['m:' + `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}`, d.toLocaleDateString(undefined, { month: 'short', year: 'numeric' }), 'month']
      }
      case 'topic': {
        const t = topicOf.get(r[0])
        return t != null ? ['t:' + t, topicName.get(t) || 'topic', 'topic', t] : ['stem', 'Unsorted', 'stem']
      }
      default:
        return r[5] != null ? ['p:' + r[5], projName.get(r[5]) || 'project', 'project', r[5]] : ['stem', 'Unsorted', 'stem']
    }
  }
  const groups = new Map<string, Group & { idx: number[] }>()
  const gOf: string[] = new Array(n)
  recs.forEach((r, i) => {
    const [k, label, kind, id] = keyOf(r)
    gOf[i] = k
    if (!groups.has(k)) groups.set(k, { key: k, label, count: 0, color: '', kind, id, idx: [] })
    const g = groups.get(k)!
    g.count++
    g.idx.push(i)
  })
  const ordered = [...groups.values()].sort((a, b) => (opts.groupBy === 'month' ? b.key.localeCompare(a.key) : b.count - a.count))
  const pal = PALETTES[opts.palette]
  ordered.forEach((g, i) => (g.color = g.key === 'stem' ? '#8a8a8a' : pal[i % pal.length]))

  // time rank: 0 = newest … 1 = oldest (rank-based so a busy month doesn't crowd one spot)
  const byDate = recs.map((r, i) => [r[4] || 0, i] as const).sort((a, b) => b[0] - a[0])
  const t = new Float32Array(n)
  byDate.forEach(([, i], k) => (t[i] = n > 1 ? k / (n - 1) : 0))
  if (!opts.newestTop) for (let i = 0; i < n; i++) t[i] = 1 - t[i]

  // group anchors on the cortex: golden spiral over the upper/side surface, big groups first
  const anchorA = new Map<string, THREE.Vector3>()
  const anchorDir = new Map<string, THREE.Vector3>()
  const golden = Math.PI * (3 - Math.sqrt(5))
  ordered.forEach((g, i) => {
    const m = ordered.length
    const y = 0.92 - (1.45 * (i + 0.5)) / Math.max(m, 1) // stay above the underside
    const rad = Math.sqrt(Math.max(0, 1 - y * y))
    const th = golden * i * 1.0 + 0.6
    const dir = new V(Math.cos(th) * rad, y, Math.sin(th) * rad).normalize()
    anchorDir.set(g.key, dir)
    anchorA.set(g.key, cortex(dir, 1.04))
  })

  // spheres layout: groups on a sunflower spiral facing the camera
  const anchorB = new Map<string, THREE.Vector3>()
  const gRad = new Map<string, number>()
  let maxR = 0
  for (const g of ordered) {
    const pts = g.idx.reduce((s, i) => s + Math.max(1, Math.min(400, recs[i][7] || 1)), 0)
    const r = 0.16 + 0.06 * Math.cbrt(pts)
    gRad.set(g.key, r)
    maxR = Math.max(maxR, r)
  }
  // pack by area: each group's distance from the centre grows with the area already placed
  let cum = 0
  ordered.forEach((g, i) => {
    const gr = gRad.get(g.key) || 0.3
    const rr = i === 0 ? 0 : Math.sqrt(cum) * 0.6 + gr
    cum += (2.3 * gr) ** 2
    const th = i * golden
    anchorB.set(g.key, new V(Math.cos(th) * rr * 1.3, -1.3 + Math.sin(th) * rr, 0))
  })
  void maxR
  // timeline layout: x = time, lane = group (top 14 lanes)
  const lane = new Map<string, number>()
  ordered.forEach((g, i) => lane.set(g.key, Math.min(i, 14)))
  const timelinePos = (i: number, r: () => number, out: THREE.Vector3) => {
    const tt = opts.newestTop ? 1 - t[i] : t[i]
    const l = lane.get(gOf[i]) ?? 14
    out.set((tt - 0.5) * 8.6 + gauss(r) * 0.05, 2.0 - l * 0.5 + gauss(r) * 0.07, gauss(r) * 0.15)
    return out
  }
  if (opts.layout === 'timeline') ordered.forEach((g) => anchorB.set(g.key, new V(-5.0, 2.0 - (lane.get(g.key) ?? 14) * 0.5, 0)))

  // ---------- points ----------
  let total = 0
  const per = recs.map((r) => Math.max(1, Math.min(400, r[7] || Math.ceil((r[6] || 0) / 220) || 1)))
  for (const k of per) total += k
  const posA = new Float32Array(total * 3)
  const posB = new Float32Array(total * 3)
  const owner = new Int32Array(total)
  const isHead = new Uint8Array(total)
  const shade = new Float32Array(total)
  const headA = new Float32Array(n * 3)
  const headB = new Float32Array(n * 3)
  const nRoots = 11
  const p = new V(), q = new V(), dir = new V(), tan = new V(), tmp = new V(), e = new V()
  let w = 0
  const put = (i: number, a: THREE.Vector3, b: THREE.Vector3, head: boolean, r: () => number) => {
    posA[w * 3] = a.x; posA[w * 3 + 1] = a.y; posA[w * 3 + 2] = a.z
    posB[w * 3] = b.x; posB[w * 3 + 1] = b.y; posB[w * 3 + 2] = b.z
    owner[w] = i
    isHead[w] = head ? 1 : 0
    shade[w] = 0.62 + 0.38 * r()
    w++
  }

  recs.forEach((rec, i) => {
    const r = rng(rec[0] * 2654435761 + 17)
    const k = per[i]
    const g = gOf[i]
    // --- layout B (sphere or timeline) target for each point
    const center = new V()
    if (opts.layout === 'timeline') timelinePos(i, r, center)
    else {
      const gr = gRad.get(g) || 0.3
      const u = new V(gauss(r), gauss(r), gauss(r)).normalize().multiplyScalar(gr * Math.cbrt(r()) * 0.92)
      center.copy(anchorB.get(g)!).add(u)
    }
    const jit = opts.layout === 'timeline' ? 0.045 : 0.06 + (gRad.get(g) || 0.3) * 0.14
    const bAt = (out: THREE.Vector3) => out.set(center.x + gauss(r) * jit, center.y + gauss(r) * jit, center.z + gauss(r) * jit)

    // --- anatomy: cortex fibre → descent → spine → side nerve / root
    const ad = anchorDir.get(g)!
    const spread = 0.12 + 0.5 * Math.sqrt((groups.get(g)!.count || 1) / Math.max(1, n))
    dir.set(ad.x + gauss(r) * spread, ad.y + gauss(r) * spread * 0.8, ad.z + gauss(r) * spread)
    if (dir.y < -0.45) dir.y = -0.45 + r() * 0.2
    dir.normalize()
    const depth = 0.9 + r() * 0.1
    tan.set(gauss(r), gauss(r), gauss(r)).cross(dir).normalize()
    const nCortex = k <= 2 ? k : Math.ceil(k * 0.6)
    const nDescent = k <= 2 ? 0 : Math.round(k * 0.08)
    const nLow = k - nCortex - nDescent
    const ti = t[i]
    const toRoot = ti > 0.8
    const ue = toRoot ? 1 : 0.05 + 0.95 * (ti / 0.8)
    const sa = r() * Math.PI * 2
    const sr = 0.25 + 0.75 * Math.sqrt(r())
    const root = Math.floor(r() * nRoots)
    const branch = r()
    const vEnd = toRoot ? 0.25 + 0.75 * ((ti - 0.8) / 0.2) : 0
    const sideLen = 0.35 + r() * 0.9
    const sideDrop = 0.25 + r() * 0.55

    // record head point
    cortex(dir, depth, p)
    headA.set([p.x, p.y, p.z], i * 3)
    headB.set([center.x, center.y, center.z], i * 3)
    put(i, p, center, true, r)

    // cortex fibre: a curling walk over the surface (gyri)
    const step = 0.028 + r() * 0.012
    const curl = (r() - 0.5) * 0.9
    for (let j = 1; j < nCortex; j++) {
      tan.applyAxisAngle(dir, curl + gauss(r) * 0.35)
      dir.addScaledVector(tan, step).normalize()
      if (dir.y < -0.5) dir.y = -0.5
      tan.sub(tmp.copy(dir).multiplyScalar(tan.dot(dir))).normalize()
      cortex(dir, depth - r() * 0.04, p)
      put(i, p, bAt(q), false, r)
    }
    // descent through the white matter to the brainstem
    e.copy(p)
    const ctrl = new V().lerpVectors(e, HEAD_C, 0.7).add(new V(0, -0.55, -0.1))
    for (let j = 0; j < nDescent; j++) {
      const s = (j + 1) / (nDescent + 1)
      p.copy(e).multiplyScalar((1 - s) * (1 - s)).addScaledVector(ctrl, 2 * (1 - s) * s).addScaledVector(STEM_TOP, s * s)
      p.x += gauss(r) * 0.03; p.y += gauss(r) * 0.03; p.z += gauss(r) * 0.03
      put(i, p, bAt(q), false, r)
    }
    // spine, then a side nerve (or a root for the oldest material)
    const nSpine = toRoot ? Math.ceil(nLow * 0.55) : Math.ceil(nLow * 0.72)
    for (let j = 0; j < nLow; j++) {
      if (j < nSpine) {
        const u = ue * ((j + 0.5) / nSpine)
        spineAt(u, p)
        const rad = spineRadius(u) * sr
        p.x += Math.cos(sa) * rad + gauss(r) * 0.01
        p.z += Math.sin(sa) * rad + gauss(r) * 0.01
        p.y += gauss(r) * 0.012
      } else {
        const s = (j - nSpine + 1) / Math.max(1, nLow - nSpine)
        if (toRoot) {
          rootAt(root, nRoots, Math.min(1, s * vEnd + 0.02), branch, p)
          p.x += gauss(r) * 0.03; p.y += gauss(r) * 0.03; p.z += gauss(r) * 0.03
        } else {
          spineAt(ue, p)
          const out = s * sideLen
          p.x += Math.cos(sa) * (spineRadius(ue) + out) + gauss(r) * 0.02
          p.z += Math.sin(sa) * (spineRadius(ue) + out) * 0.8 + gauss(r) * 0.02
          p.y += -sideDrop * s * s + Math.sin(s * 6 + sa) * 0.03
        }
      }
      put(i, p, bAt(q), false, r)
    }
  })

  if (opts.layout !== 'timeline' && total) {
    let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity
    for (const g of ordered) {
      const a = anchorB.get(g.key)!, rr = gRad.get(g.key) || 0.3
      x0 = Math.min(x0, a.x - rr); x1 = Math.max(x1, a.x + rr); y0 = Math.min(y0, a.y - rr); y1 = Math.max(y1, a.y + rr)
    }
    const cx = (x0 + x1) / 2, cy = (y0 + y1) / 2
    const k = Math.min(4.4 / Math.max(0.01, (x1 - x0) / 2), 3.6 / Math.max(0.01, (y1 - y0) / 2), 1.6)
    const fit = (arr: Float32Array) => {
      for (let j = 0; j < arr.length; j += 3) {
        arr[j] = (arr[j] - cx) * k
        arr[j + 1] = (arr[j + 1] - cy) * k - 1.2
        arr[j + 2] *= k
      }
    }
    fit(posB)
    fit(headB)
    for (const a of anchorB.values()) a.set((a.x - cx) * k, (a.y - cy) * k - 1.2 + (gRad.get([...anchorB.entries()].find((e) => e[1] === a)![0]) || 0.3) * k, a.z * k)
  }
  const groupList: Group[] = ordered.map(({ idx: _i, ...g }) => g)
  return { posA, posB, owner, isHead, shade, gOf, groups, groupList, anchorA, anchorB, headA, headB, t, idIndex: new Map(recs.map((r, i) => [r[0], i])) }
}

export function Brain3D({ data, opts, highlight, focusGroup, onHover, onClick, onGroups, onRenderer }: Props) {
  const host = useRef<HTMLDivElement>(null)
  const labelHost = useRef<HTMLDivElement>(null)
  const three = useRef<any>({})

  const layout = useMemo(() => buildLayout(data, opts), [data, opts.groupBy, opts.layout, opts.palette, opts.newestTop])

  useEffect(() => {
    onGroups(layout.groupList)
  }, [layout, onGroups])

  // ---------- scene (once) ----------
  useEffect(() => {
    const el = host.current!
    const renderer = new THREE.WebGLRenderer({ antialias: false, alpha: false, powerPreference: 'high-performance' })
    // The brain glows additively, so it keeps a dark canvas: the theme's background in dark themes, black in light ones.
    const applyBg = () => {
      const c = new THREE.Color(getComputedStyle(document.documentElement).getPropertyValue('--color-black').trim() || '#000')
      const hsl = { h: 0, s: 0, l: 0 }
      c.getHSL(hsl)
      renderer.setClearColor(hsl.l > 0.35 ? 0x000000 : c, 1)
    }
    applyBg()
    const themeWatch = new MutationObserver(applyBg)
    themeWatch.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
    renderer.setSize(el.clientWidth, el.clientHeight)
    el.appendChild(renderer.domElement)
    // report which GPU actually renders (so the user can confirm it is the discrete card)
    try {
      const gl = renderer.getContext()
      const ext = gl.getExtension('WEBGL_debug_renderer_info')
      onRenderer?.(ext ? String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)) : String(gl.getParameter(gl.RENDERER)))
    } catch {
      /* not critical */
    }
    const scene = new THREE.Scene()
    const camera = new THREE.PerspectiveCamera(38, el.clientWidth / el.clientHeight, 0.05, 200)
    const controls = new OrbitControls(camera, renderer.domElement)
    controls.enableDamping = true
    controls.dampingFactor = 0.08
    controls.minDistance = 0.25
    controls.maxDistance = 45
    // the wheel zooms toward whatever is under the mouse, not toward the middle of the screen
    controls.zoomToCursor = true
    controls.zoomSpeed = 1.2

    const material = new THREE.ShaderMaterial({
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      uniforms: { uScale: { value: 1 }, uPix: { value: 1 }, uMix: { value: 0 } },
      vertexShader: `
        attribute vec3 pos2; attribute float size; attribute float alpha; attribute vec3 color;
        uniform float uScale; uniform float uPix; uniform float uMix;
        varying vec3 vColor; varying float vAlpha;
        void main() {
          vec3 p = mix(position, pos2, uMix);
          vec4 mv = modelViewMatrix * vec4(p, 1.0);
          vColor = color; vAlpha = alpha;
          gl_PointSize = clamp(size * uScale * uPix * (36.0 / -mv.z), 1.2, 16.0);
          gl_Position = projectionMatrix * mv;
        }`,
      fragmentShader: `
        varying vec3 vColor; varying float vAlpha;
        void main() {
          float d = length(gl_PointCoord - 0.5);
          if (d > 0.5) discard;
          float a = smoothstep(0.5, 0.05, d);
          gl_FragColor = vec4(vColor * a, a * vAlpha);
        }`,
    })
    const geometry = new THREE.BufferGeometry()
    const points = new THREE.Points(geometry, material)
    points.frustumCulled = false
    scene.add(points)
    const linkMat = new THREE.LineBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.08, blending: THREE.AdditiveBlending, depthWrite: false })
    const linkGeo = new THREE.BufferGeometry()
    const lines = new THREE.LineSegments(linkGeo, linkMat)
    lines.frustumCulled = false
    scene.add(lines)
    const hoverMat = new THREE.LineBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.55, blending: THREE.AdditiveBlending, depthWrite: false })
    const hoverGeo = new THREE.BufferGeometry()
    const hoverLines = new THREE.LineSegments(hoverGeo, hoverMat)
    hoverLines.frustumCulled = false
    scene.add(hoverLines)

    const st = three.current
    Object.assign(st, { renderer, scene, camera, controls, material, geometry, linkGeo, linkMat, hoverGeo, dirty: true, mix: 0, mixTarget: 0, fps: 60 })
    controls.addEventListener('change', () => (st.dirty = true))
    if (import.meta.env.DEV) (window as any).__mcBrain = st // dev-only handle for testing

    // screen-space picking (positions are blended in the shader, so pick on the CPU with the same blend)
    const mouse = { x: -1, y: -1, in: false }
    let hoverIdx = -1
    let down = { x: 0, y: 0, t: 0 }
    const vp = new THREE.Matrix4()
    const hit = new THREE.Vector3()
    const pick = (radius = 8) => {
      if (!st.count || !mouse.in) return -1
      const w = renderer.domElement.clientWidth, h = renderer.domElement.clientHeight
      vp.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse)
      const m = vp.elements, A = st.posA as Float32Array, B = st.posB as Float32Array, al = st.alphaArr as Float32Array
      const k = (st.mixEased ?? st.mix) as number
      let best = -1, bestD = radius * radius
      for (let i = 0; i < st.count; i++) {
        if (al && al[i] < 0.2) continue
        const x = A[i * 3] + (B[i * 3] - A[i * 3]) * k, y = A[i * 3 + 1] + (B[i * 3 + 1] - A[i * 3 + 1]) * k, z = A[i * 3 + 2] + (B[i * 3 + 2] - A[i * 3 + 2]) * k
        const cw = m[3] * x + m[7] * y + m[11] * z + m[15]
        if (cw <= 0) continue
        const sx = ((m[0] * x + m[4] * y + m[8] * z + m[12]) / cw + 1) * 0.5 * w
        const sy = (1 - (m[1] * x + m[5] * y + m[9] * z + m[13]) / cw) * 0.5 * h
        const d = (sx - mouse.x) ** 2 + (sy - mouse.y) ** 2
        if (d < bestD) (bestD = d, best = i, hit.set(x, y, z))
      }
      return best
    }

    // Zooming in makes the spot under the mouse the new centre: after the wheel stops, the view glides
    // (a pan, so nothing spins) until that spot is in the middle, and turning/orbiting then goes around it.
    let wheelTimer = 0
    const onWheel = (e: WheelEvent) => {
      st.glide = null
      window.clearTimeout(wheelTimer)
      if (e.deltaY >= 0) return // zooming out keeps the current centre
      wheelTimer = window.setTimeout(() => {
        if (pick(70) < 0) return // empty space: plain zoom toward the cursor
        st.glide = { from: controls.target.clone(), to: hit.clone(), t0: performance.now() }
        st.dirty = true
      }, 140)
    }
    renderer.domElement.addEventListener('wheel', onWheel, { passive: true })
    renderer.domElement.addEventListener('pointerdown', () => (st.glide = null))
    let pickPending = false
    const onMove = (e: PointerEvent) => {
      const r = renderer.domElement.getBoundingClientRect()
      mouse.x = e.clientX - r.left
      mouse.y = e.clientY - r.top
      mouse.in = true
      pickPending = true
    }
    const onDown = (e: PointerEvent) => (down = { x: e.clientX, y: e.clientY, t: performance.now() })
    const onUp = (e: PointerEvent) => {
      if (Math.hypot(e.clientX - down.x, e.clientY - down.y) < 5 && performance.now() - down.t < 400 && hoverIdx >= 0) st.onClick?.(st.ids[st.owner[hoverIdx]])
    }
    const onLeave = () => {
      mouse.in = false
      hoverIdx = -1
      st.onHover?.(null)
      st.setHoverLinks?.(-1)
    }
    renderer.domElement.addEventListener('pointermove', onMove)
    renderer.domElement.addEventListener('pointerdown', onDown)
    renderer.domElement.addEventListener('pointerup', onUp)
    renderer.domElement.addEventListener('pointerleave', onLeave)

    const ro = new ResizeObserver(() => {
      const w = el.clientWidth, h = el.clientHeight
      if (!w || !h) return
      renderer.setSize(w, h)
      camera.aspect = w / h
      camera.updateProjectionMatrix()
      st.dirty = true
    })
    ro.observe(el)

    // Render only when something changed; when turning, cap the frame rate (30 fps in low-power mode).
    let raf = 0
    let last = 0
    const tmp = new THREE.Vector3()
    const loop = (now: number) => {
      raf = requestAnimationFrame(loop)
      if (document.hidden) return
      if (st.mix !== st.mixTarget) {
        // time-based so the morph always finishes in ~0.9 s, however slow the frame rate
        const dt = Math.min(0.25, (now - (st.lastMixT || now)) / 900)
        const dir = Math.sign(st.mixTarget - st.mix)
        st.mix = dir > 0 ? Math.min(st.mixTarget, st.mix + Math.max(dt, 0.004)) : Math.max(st.mixTarget, st.mix - Math.max(dt, 0.004))
        const e = st.mix * st.mix * (3 - 2 * st.mix)
        material.uniforms.uMix.value = e
        st.mixEased = e
        st.dirty = true
      }
      st.lastMixT = now
      if (st.glide) {
        const g = st.glide as { from: THREE.Vector3; to: THREE.Vector3; t0: number }
        const t = Math.min(1, (now - g.t0) / 450)
        const e = t * t * (3 - 2 * t)
        tmp.lerpVectors(g.from, g.to, e).sub(controls.target)
        controls.target.add(tmp)
        camera.position.add(tmp)
        if (t >= 1) st.glide = null
        st.dirty = true
      }
      const turning = controls.autoRotate
      if (turning && !st.glide && now - last < 1000 / st.fps - 2) return
      controls.update()
      if (pickPending) {
        pickPending = false
        const idx = pick()
        if (idx !== hoverIdx) {
          hoverIdx = idx
          renderer.domElement.style.cursor = idx >= 0 ? 'pointer' : 'grab'
          st.setHoverLinks?.(idx >= 0 ? st.owner[idx] : -1)
          st.dirty = true
        }
        if (idx >= 0) st.onHover?.({ index: idx, x: mouse.x, y: mouse.y })
        else st.onHover?.(null)
      }
      if (!st.dirty && !turning) return
      st.dirty = false
      last = now
      if (st.glows?.length) {
        const k = (st.mixEased ?? st.mix) as number
        for (const gl of st.glows as { s: THREE.Sprite; a: THREE.Vector3; b: THREE.Vector3 }[]) {
          gl.s.position.lerpVectors(gl.a, gl.b, k)
          const [s0, s1] = gl.s.userData.size as number[]
          const sz = s0 + (s1 - s0) * k
          gl.s.scale.set(sz, sz, 1)
        }
      }
      if (st.labels && labelHost.current) {
        const w = renderer.domElement.clientWidth, h = renderer.domElement.clientHeight
        const placed: { x: number; y: number; w: number }[] = []
        for (const l of st.labels as { el: HTMLDivElement; a: THREE.Vector3; b: THREE.Vector3 }[]) {
          tmp.lerpVectors(l.a, l.b, st.mixEased ?? st.mix).project(camera)
          const x = ((tmp.x + 1) / 2) * w, y = ((1 - tmp.y) / 2) * h
          const lw = l.el.offsetWidth || 80
          const clash = placed.some((q) => Math.abs(q.y - y) < 15 && Math.abs(q.x - x) < (q.w + lw) / 2 + 8)
          const vis = tmp.z < 1 && Math.abs(tmp.x) < 1.05 && Math.abs(tmp.y) < 1.05 && !clash
          if (vis) placed.push({ x, y, w: lw })
          l.el.style.opacity = vis ? '' : '0'
          l.el.style.transform = `translate(${x}px, ${y}px) translate(-50%, -120%)`
        }
      }
      renderer.render(scene, camera)
    }
    raf = requestAnimationFrame(loop)
    return () => {
      cancelAnimationFrame(raf)
      window.clearTimeout(wheelTimer)
      renderer.domElement.removeEventListener('wheel', onWheel)
      ro.disconnect()
      controls.dispose()
      themeWatch.disconnect()
      renderer.dispose()
      geometry.dispose()
      linkGeo.dispose()
      hoverGeo.dispose()
      material.dispose()
      el.removeChild(renderer.domElement)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // ---------- quality / power ----------
  useEffect(() => {
    const st = three.current
    const dpr = opts.lowPower ? 1 : Math.min(window.devicePixelRatio, 1.5)
    st.renderer.setPixelRatio(dpr)
    st.renderer.setSize(host.current!.clientWidth, host.current!.clientHeight)
    st.material.uniforms.uPix.value = dpr
    st.fps = opts.lowPower ? 30 : 60
    st.dirty = true
  }, [opts.lowPower])

  // ---------- data → buffers ----------
  useEffect(() => {
    const st = three.current
    const recs = data.records
    const total = layout.owner.length
    st.ids = recs.map((r) => r[0])
    st.count = total
    st.owner = layout.owner
    st.posA = layout.posA
    st.posB = layout.posB
    const colors = new Float32Array(total * 3)
    const sizes = new Float32Array(total)
    const alpha = new Float32Array(total)
    const pal = PALETTES[opts.palette]
    const recColor = recs.map((r, i) => {
      const c = new THREE.Color()
      if (opts.colorBy === 'source') c.set(source(r[3]).color)
      else if (opts.colorBy === 'age') {
        const tt = layout.t[i]
        const f = tt * (pal.length - 1)
        const a = new THREE.Color(pal[Math.floor(f)]), b = new THREE.Color(pal[Math.min(pal.length - 1, Math.floor(f) + 1)])
        c.copy(a).lerp(b, f - Math.floor(f))
      } else c.set(layout.groups.get(layout.gOf[i])?.color || '#aaaaaa')
      return c
    })
    for (let j = 0; j < total; j++) {
      const o = layout.owner[j]
      const c = recColor[o]
      const s = layout.shade[j]
      colors[j * 3] = c.r * s
      colors[j * 3 + 1] = c.g * s
      colors[j * 3 + 2] = c.b * s
      const head = layout.isHead[j] === 1
      sizes[j] = (head ? 2.8 : 1.35) * opts.pointSize
      alpha[j] = head ? 1 : 0.85
      if (highlight) {
        if (highlight.has(recs[o][0])) (sizes[j] *= 1.35, (alpha[j] = 1))
        else alpha[j] = 0.05
      } else if (focusGroup) {
        if (layout.gOf[o] !== focusGroup) alpha[j] *= 0.08
      }
    }
    st.alphaArr = alpha
    const geo: THREE.BufferGeometry = st.geometry
    geo.setAttribute('position', new THREE.BufferAttribute(layout.posA, 3))
    geo.setAttribute('pos2', new THREE.BufferAttribute(layout.posB, 3))
    geo.setAttribute('color', new THREE.BufferAttribute(colors, 3))
    geo.setAttribute('size', new THREE.BufferAttribute(sizes, 1))
    geo.setAttribute('alpha', new THREE.BufferAttribute(alpha, 1))

    // similarity links between record heads (blended like the points)
    const headAt = (i: number, out: number[]) => {
      const k = st.mixTarget
      for (let d = 0; d < 3; d++) out.push(layout.headA[i * 3 + d] + (layout.headB[i * 3 + d] - layout.headA[i * 3 + d]) * k)
    }
    const lp: number[] = []
    if (opts.showLinks) {
      for (const [a, b] of data.links) {
        const ia = layout.idIndex.get(a), ib = layout.idIndex.get(b)
        if (ia == null || ib == null) continue
        if (highlight && !(highlight.has(a) || highlight.has(b))) continue
        if (focusGroup && layout.gOf[ia] !== focusGroup && layout.gOf[ib] !== focusGroup) continue
        headAt(ia, lp)
        headAt(ib, lp)
      }
    }
    st.linkGeo.setAttribute('position', new THREE.Float32BufferAttribute(lp, 3))
    st.linkMat.opacity = opts.linkOpacity
    const byRec = new Map<number, number[]>()
    for (const [a, b] of data.links) {
      const ia = layout.idIndex.get(a), ib = layout.idIndex.get(b)
      if (ia == null || ib == null) continue
      if (!byRec.has(ia)) byRec.set(ia, [])
      if (!byRec.has(ib)) byRec.set(ib, [])
      byRec.get(ia)!.push(ib)
      byRec.get(ib)!.push(ia)
    }
    st.setHoverLinks = (rec: number) => {
      const hp: number[] = []
      if (rec >= 0) for (const o of byRec.get(rec) || []) (headAt(rec, hp), headAt(o, hp))
      st.hoverGeo.setAttribute('position', new THREE.Float32BufferAttribute(hp, 3))
    }
    st.setHoverLinks(-1)

    st.onHover = (h: { index: number; x: number; y: number } | null) => {
      if (!h) return onHover(null)
      const o = layout.owner[h.index]
      const r = recs[o]
      if (!r) return onHover(null)
      onHover({ id: r[0], title: r[1], source: r[3], date: r[4], group: layout.groups.get(layout.gOf[o])?.label || '', passages: r[7] || 0, x: h.x, y: h.y })
    }
    st.onClick = onClick
    st.dirty = true
  }, [data, layout, opts.colorBy, opts.palette, opts.pointSize, opts.showLinks, opts.linkOpacity, opts.form, highlight, focusGroup, onHover, onClick])

  // ---------- labels ----------
  useEffect(() => {
    const st = three.current
    const hostEl = labelHost.current!
    hostEl.innerHTML = ''
    st.labels = []
    if (!opts.showLabels) return
    const top = layout.groupList.filter((g) => g.kind !== 'stem').slice(0, opts.layout === 'timeline' ? 15 : 9)
    for (const g of top) {
      const a = layout.anchorA.get(g.key), b = layout.anchorB.get(g.key)
      if (!a || !b) continue
      const el = document.createElement('div')
      el.className = 'absolute left-0 top-0 pointer-events-none whitespace-nowrap text-[11px] text-white/90 transition-opacity rounded-full border border-white/10 bg-black/70 pl-1.5 pr-2 py-[1px] flex items-center gap-1.5'
      const dot = document.createElement('span')
      dot.className = 'inline-block h-1.5 w-1.5 rounded-full'
      dot.style.background = g.color
      dot.style.boxShadow = `0 0 6px ${g.color}`
      const txt = document.createElement('span')
      txt.textContent = g.label
      const cnt = document.createElement('span')
      cnt.className = 'text-white/45 tabular-nums'
      cnt.textContent = String(g.count)
      el.append(dot, txt, cnt)
      hostEl.appendChild(el)
      st.labels.push({ el, a: a.clone(), b: b.clone().add(new THREE.Vector3(0, opts.layout === 'timeline' ? 0.15 : 0.35, 0)) })
    }
    st.dirty = true
  }, [layout, opts.showLabels, opts.layout])

  // ---------- group glow (one soft additive sprite per larger group) ----------
  useEffect(() => {
    const st = three.current
    if (!st.scene) return
    for (const sp of (st.glows || []) as { s: THREE.Sprite }[]) (st.scene.remove(sp.s), sp.s.material.dispose())
    st.glows = []
    if (opts.glow && !st.glowTex) {
      const c = document.createElement('canvas')
      c.width = c.height = 128
      const g2 = c.getContext('2d')!
      const grd = g2.createRadialGradient(64, 64, 0, 64, 64, 64)
      grd.addColorStop(0, 'rgba(255,255,255,1)')
      grd.addColorStop(0.35, 'rgba(255,255,255,0.35)')
      grd.addColorStop(1, 'rgba(255,255,255,0)')
      g2.fillStyle = grd
      g2.fillRect(0, 0, 128, 128)
      st.glowTex = new THREE.CanvasTexture(c)
    }
    if (opts.glow && opts.colorBy === 'group') {
      const max = Math.max(1, ...layout.groupList.map((g) => g.count))
      for (const g of layout.groupList.filter((x) => x.kind !== 'stem').slice(0, 14)) {
        const a = layout.anchorA.get(g.key), b = layout.anchorB.get(g.key)
        if (!a || !b) continue
        const dim = focusGroup && focusGroup !== g.key ? 0.25 : 1
        const mat = new THREE.SpriteMaterial({ map: st.glowTex, color: new THREE.Color(g.color), transparent: true, opacity: (highlight ? 0.05 : 0.16) * dim, blending: THREE.AdditiveBlending, depthWrite: false, depthTest: false })
        const sp = new THREE.Sprite(mat)
        const k = 0.35 + Math.sqrt(g.count / max)
        sp.userData.size = [2.2 * k, 3.2 * k] // anatomy, layout
        sp.renderOrder = -1
        st.scene.add(sp)
        st.glows.push({ s: sp, a: a.clone(), b: b.clone() })
      }
    }
    st.dirty = true
  }, [layout, opts.glow, opts.colorBy, focusGroup, highlight])

  // ---------- form, motion, camera ----------
  useEffect(() => {
    const st = three.current
    st.mixTarget = opts.form
    st.dirty = true
  }, [opts.form])
  useEffect(() => {
    const { controls } = three.current
    controls.autoRotate = opts.turning
    controls.autoRotateSpeed = 0.5 * opts.speed
    three.current.dirty = true
  }, [opts.turning, opts.speed])
  useEffect(() => {
    const st = three.current
    const reset = () => {
      st.glide = null
      if (opts.layout === 'timeline' && opts.form > 0.5) {
        st.camera.position.set(1.0, -1.4, 13.5)
        st.controls.target.set(1.0, -1.4, 0)
      } else if (opts.form > 0.5) {
        st.camera.position.set(0, -1.2, 13)
        st.controls.target.set(0, -1.2, 0)
      } else {
        st.camera.position.set(5.4, 0.2, 20)
        st.controls.target.set(0, -1.85, -0.2)
      }
      st.dirty = true
    }
    reset()
    st.resetCamera = reset
    const el = host.current
    el?.addEventListener('mc-reset', reset)
    return () => el?.removeEventListener('mc-reset', reset)
  }, [opts.layout, opts.form > 0.5])

  return (
    <div className="absolute inset-0">
      <div ref={host} className="absolute inset-0 brain-host" style={{ cursor: 'grab' }} />
      <div ref={labelHost} className="absolute inset-0 pointer-events-none overflow-hidden" />
    </div>
  )
}

export function resetBrainCamera() {
  document.querySelector('.brain-host')?.dispatchEvent(new CustomEvent('mc-reset'))
}
