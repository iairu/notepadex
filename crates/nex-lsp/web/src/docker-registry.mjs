// The tags of images on Docker Hub, for the Dockerfile server. Docker Hub
// answers no web page of another site, so there are none here.

export class DockerRegistryClient {
  getTags() {
    return Promise.resolve([]);
  }
}
