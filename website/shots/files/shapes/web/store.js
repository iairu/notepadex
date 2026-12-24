const cache = new Map();

export async function load(url) {
  if (!cache.has(url)) {
    const answer = await fetch(url);
    if (!answer.ok) {
      console.log("could not load", url, answer.status);
      return [];
    }
    cache.set(url, await answer.json());
    console.log("loaded", url);
  }
  return cache.get(url);
}
